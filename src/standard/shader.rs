use super::*;

pub(super) const DEFAULT: &str = "Texture2D InputTexture : register(t0);\nSamplerState InputSampler : register(s0);\nfloat4 main(float4 pos : SV_POSITION, float4 posScene : SCENE_POSITION, float4 uv : TEXCOORD0) : SV_Target {\n    float4 color = InputTexture.Sample(InputSampler, uv.xy);\n    return color;\n}";

pub(super) const SPECS: &[Spec] = &[
    spec(
        "HlslPixelShaderCodeEffect",
        "HLSLピクセルシェーダーコード",
        "加工",
        &[
            fixed("InputExpand", "入力拡張", 0., 0., 2000.),
            fixed("OutputExpand", "出力拡張", 0., 0., 2000.),
            anim("Value0", "値 0", 0., -100000., 100000.),
            anim("Value1", "値 1", 0., -100000., 100000.),
            anim("Value2", "値 2", 0., -100000., 100000.),
            anim("Value3", "値 3", 0., -100000., 100000.),
        ],
    )
    .text("Source"),
    spec(
        "HlslPixelShaderFileEffect",
        "HLSLピクセルシェーダーファイル",
        "加工",
        &[
            fixed("InputExpand", "入力拡張", 0., 0., 2000.),
            fixed("OutputExpand", "出力拡張", 0., 0., 2000.),
            anim("Value0", "値 0", 0., -100000., 100000.),
            anim("Value1", "値 1", 0., -100000., 100000.),
            anim("Value2", "値 2", 0., -100000., 100000.),
            anim("Value3", "値 3", 0., -100000., 100000.),
        ],
    )
    .file("File"),
];

#[derive(Clone, Debug)]
enum Expr {
    Number(String),
    Name(String),
    Unary(char, Box<Expr>),
    Binary(char, Box<Expr>, Box<Expr>),
    Compare(&'static str, Box<Expr>, Box<Expr>),
    Conditional(Box<Expr>, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
    Swizzle(Box<Expr>, String),
}

struct Parser {
    tokens: Vec<String>,
    at: usize,
}
impl Parser {
    fn parse(source: &str) -> Result<Expr, String> {
        if source.len() > 65_536 {
            return Err("shader source exceeds 64 KiB".into());
        }
        let (prefix, body) = return_expression(source)?;
        let prefix = prefix.rsplit('{').next().unwrap_or("");
        let mut locals = std::collections::HashMap::new();
        let mut budget = 1024usize;
        for statement in prefix.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let (ty, rest) = statement.split_once(char::is_whitespace).ok_or("unsupported shader statement")?;
            if !matches!(ty, "float" | "float2" | "float3" | "float4") {
                return Err("unsupported shader declaration".into());
            }
            let (name, value) = rest.split_once('=').ok_or("missing shader initializer")?;
            let name = name.trim();
            if !identifier(name) || locals.contains_key(name) || locals.len() >= 32 {
                return Err("invalid or duplicate shader variable or too many locals".into());
            }
            let expr = expand(Self::parse_expression(value)?, &locals, &mut budget, 0)?;
            validate(&expr)?;
            locals.insert(name, expr);
        }
        let expr = expand(Self::parse_expression(body)?, &locals, &mut budget, 0)?;
        validate(&expr)?;
        Ok(expr)
    }
    fn parse_expression(source: &str) -> Result<Expr, String> {
        let tokens = tokenize(source)?;
        if tokens.len() > 256 {
            return Err("shader exceeds 256 tokens".into());
        }
        let mut p = Self { tokens, at: 0 };
        let expr = p.expression(0, 0)?;
        if p.at != p.tokens.len() {
            return Err("unsupported syntax after return expression".into());
        }
        Ok(expr)
    }
    fn expression(&mut self, min: u8, depth: usize) -> Result<Expr, String> {
        if depth > 64 {
            return Err("shader expression is too deeply nested".into());
        }
        let token = self.next().ok_or("incomplete shader expression")?;
        let mut lhs = match token.as_str() {
            "(" => {
                let value = self.expression(0, depth + 1)?;
                self.expect(")")?;
                value
            }
            "+" | "-" => Expr::Unary(token.chars().next().unwrap(), Box::new(self.expression(7, depth + 1)?)),
            _ if token.as_bytes().first().is_some_and(u8::is_ascii_digit) || token.starts_with('.') => {
                Expr::Number(token)
            }
            _ if token.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') => {
                if self.peek() == Some("(") {
                    self.next();
                    let mut args = Vec::new();
                    if self.peek() != Some(")") {
                        loop {
                            args.push(self.expression(0, depth + 1)?);
                            if self.peek() != Some(",") {
                                break;
                            }
                            self.next();
                        }
                    }
                    self.expect(")")?;
                    Expr::Call(token, args)
                } else {
                    Expr::Name(token)
                }
            }
            _ => return Err(format!("unsupported shader token: {token}")),
        };
        loop {
            if self.peek() == Some(".") {
                self.next();
                let member = self.next().ok_or("missing member")?;
                if matches!(&lhs, Expr::Name(n) if n == "InputTexture")
                    && member == "Sample"
                    && self.peek() == Some("(")
                {
                    self.next();
                    let mut args = Vec::new();
                    if self.peek() != Some(")") {
                        loop {
                            args.push(self.expression(0, depth + 1)?);
                            if self.peek() != Some(",") {
                                break;
                            }
                            self.next();
                        }
                    }
                    self.expect(")")?;
                    lhs = Expr::Call("InputTexture.Sample".into(), args);
                    continue;
                }
                if member.is_empty() || member.len() > 4 || !member.chars().all(|c| "xyzwrgba".contains(c)) {
                    return Err("unsupported member access".into());
                }
                lhs = Expr::Swizzle(Box::new(lhs), member);
                continue;
            }
            let Some(op) = self.peek() else { break };
            let comparison = match op {
                "<" => Some("lt"),
                "<=" => Some("lte"),
                ">" => Some("gt"),
                ">=" => Some("gte"),
                "==" => Some("eq"),
                "!=" => Some("neq"),
                _ => None,
            };
            if let Some(op) = comparison {
                if min > 0 {
                    break;
                }
                self.next();
                let rhs = self.expression(1, depth + 1)?;
                lhs = Expr::Compare(op, Box::new(lhs), Box::new(rhs));
                continue;
            }
            let (prec, ch) = match op {
                "+" => (1, '+'),
                "-" => (1, '-'),
                "*" => (2, '*'),
                "/" => (2, '/'),
                _ => break,
            };
            if prec < min {
                break;
            }
            self.next();
            let rhs = self.expression(prec + 1, depth + 1)?;
            lhs = Expr::Binary(ch, Box::new(lhs), Box::new(rhs));
            continue;
        }
        if min == 0 && self.peek() == Some("?") {
            self.next();
            let yes = self.expression(0, depth + 1)?;
            self.expect(":")?;
            let no = self.expression(0, depth + 1)?;
            lhs = Expr::Conditional(Box::new(lhs), Box::new(yes), Box::new(no));
        }
        Ok(lhs)
    }
    fn next(&mut self) -> Option<String> {
        let t = self.tokens.get(self.at).cloned();
        self.at += usize::from(t.is_some());
        t
    }
    fn peek(&self) -> Option<&str> {
        self.tokens.get(self.at).map(String::as_str)
    }
    fn expect(&mut self, token: &str) -> Result<(), String> {
        if self.next().as_deref() == Some(token) { Ok(()) } else { Err(format!("expected {token}")) }
    }
}

fn return_expression(source: &str) -> Result<(&str, &str), String> {
    let b = source.as_bytes();
    let (mut i, mut found) = (0, None);
    while i < b.len() {
        if b[i..].starts_with(b"//") {
            i += 2;
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else if b[i..].starts_with(b"/*") {
            i += 2;
            while i + 1 < b.len() && !b[i..].starts_with(b"*/") {
                i += 1;
            }
            if i + 1 >= b.len() {
                return Err("unterminated shader comment".into());
            }
            i += 2;
        } else if b[i] == b'"' || b[i] == 39 {
            let quote = b[i];
            i += 1;
            while i < b.len() && b[i] != quote {
                if b[i] == 92 {
                    i += 1;
                }
                i += 1;
            }
            if i == b.len() {
                return Err("unterminated shader string".into());
            }
            i += 1;
        } else if b[i..].starts_with(b"return")
            && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_'))
            && (i + 6 == b.len() || !(b[i + 6].is_ascii_alphanumeric() || b[i + 6] == b'_'))
        {
            if found.is_some() {
                return Err("multiple return statements are unsupported".into());
            }
            let start = i + 6;
            let end = source[start..].find(';').map(|n| start + n).ok_or("unterminated return expression")?;
            found = Some((&source[..i], &source[start..end]));
            i = end + 1;
        } else {
            i += 1;
        }
    }
    found.ok_or_else(|| "shader must contain one return expression".into())
}

fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.bytes().next().is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn expand(
    mut expr: Expr,
    locals: &std::collections::HashMap<&str, Expr>,
    budget: &mut usize,
    depth: usize,
) -> Result<Expr, String> {
    if depth > 64 || *budget == 0 {
        return Err("expanded shader is too complex".into());
    }
    *budget -= 1;
    if let Expr::Name(name) = &expr
        && let Some(value) = locals.get(name.as_str())
    {
        // Locals are already expanded. Charge their full size without substituting a second time.
        return expand(value.clone(), &std::collections::HashMap::new(), budget, depth + 1);
    }
    let mut visit = |child: &mut Expr| -> Result<(), String> {
        let old = std::mem::replace(child, Expr::Name(String::new()));
        *child = expand(old, locals, budget, depth + 1)?;
        Ok(())
    };
    match &mut expr {
        Expr::Unary(_, x) | Expr::Swizzle(x, _) => visit(x)?,
        Expr::Binary(_, a, b) | Expr::Compare(_, a, b) => {
            visit(a)?;
            visit(b)?;
        }
        Expr::Conditional(condition, yes, no) => {
            visit(condition)?;
            visit(yes)?;
            visit(no)?;
        }
        Expr::Call(_, args) => {
            for arg in args {
                visit(arg)?;
            }
        }
        _ => (),
    }
    Ok(expr)
}

fn tokenize(source: &str) -> Result<Vec<String>, String> {
    let bytes = source.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            out.push(source[start..i].into());
            continue;
        }
        if bytes[i].is_ascii_digit() || (bytes[i] == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            let start = i;
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_digit()
                    || matches!(bytes[i], b'.' | b'e' | b'E')
                    || matches!(bytes[i], b'+' | b'-') && matches!(bytes[i - 1], b'e' | b'E'))
            {
                i += 1;
            }
            let n = source[start..i].parse::<f32>().ok().filter(|n| n.is_finite()).ok_or("invalid numeric literal")?;
            if bytes.get(i) == Some(&b'f') {
                i += 1;
            }
            out.push(n.to_string());
            continue;
        }
        if matches!(bytes[i], b'<' | b'>' | b'=' | b'!') {
            let start = i;
            i += 1;
            if bytes.get(i) == Some(&b'=') {
                i += 1;
            } else if matches!(bytes[start], b'=' | b'!') {
                return Err("unsupported shader syntax".into());
            }
            out.push(source[start..i].into());
            continue;
        }
        if "()+-*/.,;?:".as_bytes().contains(&bytes[i]) {
            out.push((bytes[i] as char).to_string());
            i += 1;
            continue;
        }
        return Err("unsupported shader syntax".into());
    }
    Ok(out)
}

fn validate(e: &Expr) -> Result<(), String> {
    match e {
        Expr::Number(_) => Ok(()),
        Expr::Name(n)
            if matches!(
                n.as_str(),
                "color"
                    | "time"
                    | "duration"
                    | "value0"
                    | "value1"
                    | "value2"
                    | "value3"
                    | "uv"
                    | "pos"
                    | "posScene"
                    | "InputSampler"
                    | "InputTexture"
            ) =>
        {
            Ok(())
        }
        Expr::Name(n) => Err(format!("unsupported shader identifier: {n}")),
        Expr::Unary(_, x) | Expr::Swizzle(x, _) => validate(x),
        Expr::Binary(_, a, b) => {
            validate(a)?;
            validate(b)
        }
        Expr::Compare(_, a, b) => {
            validate(a)?;
            validate(b)?;
            if vector_width(a) != 1 || vector_width(b) != 1 {
                return Err("shader comparisons require scalar operands".into());
            }
            Ok(())
        }
        Expr::Conditional(condition, yes, no) => {
            validate(condition)?;
            validate(yes)?;
            validate(no)?;
            if vector_width(condition) != 1 {
                return Err("shader conditional requires a scalar condition".into());
            }
            Ok(())
        }
        Expr::Call(name, args) => {
            if !matches!(
                name.as_str(),
                "float2"
                    | "float3"
                    | "float4"
                    | "InputTexture.Sample"
                    | "sin"
                    | "cos"
                    | "abs"
                    | "sqrt"
                    | "floor"
                    | "ceil"
                    | "exp"
                    | "log"
                    | "saturate"
                    | "min"
                    | "max"
                    | "pow"
                    | "lerp"
                    | "step"
                    | "smoothstep"
                    | "frac"
                    | "tan"
                    | "asin"
                    | "acos"
                    | "atan"
                    | "atan2"
                    | "dot"
                    | "length"
                    | "normalize"
                    | "reflect"
            ) {
                return Err(format!("unsupported shader function: {name}"));
            }
            for arg in args {
                validate(arg)?;
            }
            Ok(())
        }
    }
}

fn vector_width(e: &Expr) -> usize {
    match e {
        Expr::Name(name) => match name.as_str() {
            "uv" => 2,
            "pos" | "posScene" | "color" | "InputTexture" => 4,
            _ => 1,
        },
        Expr::Swizzle(_, member) => member.len(),
        Expr::Unary(_, value) => vector_width(value),
        Expr::Binary(_, lhs, rhs) => vector_width(lhs).max(vector_width(rhs)),
        Expr::Compare(_, _, _) => 1,
        Expr::Conditional(_, yes, no) => vector_width(yes).max(vector_width(no)),
        Expr::Call(name, args) => match name.as_str() {
            "float2" => 2,
            "float3" => 3,
            "float4" | "InputTexture.Sample" => 4,
            "dot" | "length" => 1,
            _ => args.iter().map(vector_width).max().unwrap_or(1),
        },
        Expr::Number(_) => 1,
    }
}

fn dot_expression(a: &Expr, b: &Expr, width: usize, v: &Video<'_>) -> Result<String, String> {
    let mut terms = Vec::with_capacity(width);
    for component in 0..width {
        terms.push(format!(
            "({})*({})",
            compile(a, component, v)?,
            compile(b, component, v)?
        ));
    }
    Ok(format!("({})", terms.join("+")))
}

fn compile(e: &Expr, channel: usize, v: &Video<'_>) -> Result<String, String> {
    // Vector operations expand a subtree multiple times. Bound intermediate results too.
    let result = compile_component(e, channel, v)?;
    if result.len() > 8192 { return Err("translated shader expression exceeds 8 KiB".into()); }
    Ok(result)
}

fn compile_component(e: &Expr, channel: usize, v: &Video<'_>) -> Result<String, String> {
    let c = match channel {
        0 => "r",
        1 => "g",
        2 => "b",
        _ => "alpha",
    };
    Ok(match e {
        Expr::Number(n) => n.clone(),
        Expr::Name(n) => match n.as_str() {
            "time" => v.seconds(),
            "duration" => v.duration.to_string(),
            "color" => format!("{c}(X,Y)/255"),
            "value0" => v.p(2),
            "value1" => v.p(3),
            "value2" => v.p(4),
            "value3" => v.p(5),
            "uv" => match channel {
                0 => "(X+0.5)/W".into(),
                1 => "(Y+0.5)/H".into(),
                _ => return Err("unsupported uv component".into()),
            },
            "pos" | "posScene" => match channel {
                0 => "(X+0.5)".into(),
                1 => "(Y+0.5)".into(),
                2 => "0".into(),
                _ => "1".into(),
            },
            _ => return Err(format!("unsupported shader identifier: {n}")),
        },
        Expr::Unary(op, x) => format!("{op}({})", compile(x, channel, v)?),
        Expr::Binary(op, a, b) => format!("({}){op}({})", compile(a, channel, v)?, compile(b, channel, v)?),
        Expr::Compare(op, a, b) => {
            let a = compile(a, 0, v)?;
            let b = compile(b, 0, v)?;
            if *op == "neq" {
                format!("not(eq({a},{b}))")
            } else {
                format!("{op}({a},{b})")
            }
        }
        Expr::Conditional(condition, yes, no) => format!(
            "if({}, {}, {})",
            compile(condition, 0, v)?,
            compile(yes, channel, v)?,
            compile(no, channel, v)?
        ),
        Expr::Swizzle(x, s) => {
            let component = match s.as_bytes()[channel.min(s.len() - 1)] {
                b'x' | b'r' => 0,
                b'y' | b'g' => 1,
                b'z' | b'b' => 2,
                _ => 3,
            };
            compile(x, component, v)?
        }
        Expr::Call(name, args) => match name.as_str() {
            "float4" | "float3" | "float2" => {
                if args.is_empty() {
                    return Err("empty vector constructor".into());
                }
                if args.len() == 1 {
                    compile(&args[0], channel, v)?
                } else {
                    let mut index = channel;
                    let component = args.iter().find(|arg| {
                        let width = vector_width(arg);
                        if index < width { return true; }
                        index -= width;
                        false
                    }).ok_or("invalid vector constructor")?;
                    compile(component, index, v)?
                }
            }
            "InputTexture.Sample" if args.len() == 2 && matches!(&args[0], Expr::Name(n) if n == "InputSampler") => {
                let u = compile(&args[1], 0, v)?;
                let w = compile(&args[1], 1, v)?;
                format!("{c}(({u})*W-0.5,({w})*H-0.5)/255")
            }
            "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "abs" | "sqrt" | "floor" | "ceil" | "exp" | "log"
                if args.len() == 1 =>
            {
                format!("{name}({})", compile(&args[0], channel, v)?)
            }
            "saturate" if args.len() == 1 => format!("clip({},0,1)", compile(&args[0], channel, v)?),
            "min" | "max" | "pow" if args.len() == 2 => {
                format!("{name}({}, {})", compile(&args[0], channel, v)?, compile(&args[1], channel, v)?)
            }
            "lerp" if args.len() == 3 => format!(
                "lerp({},{},{})",
                compile(&args[0], channel, v)?,
                compile(&args[1], channel, v)?,
                compile(&args[2], channel, v)?
            ),
            "atan2" if args.len() == 2 => {
                format!("atan2({}, {})", compile(&args[0], channel, v)?, compile(&args[1], channel, v)?)
            }
            "step" if args.len() == 2 => {
                format!("if(gte({},{}),1,0)", compile(&args[1], channel, v)?, compile(&args[0], channel, v)?)
            }
            "smoothstep" if args.len() == 3 => {
                let edge0 = compile(&args[0], channel, v)?;
                let edge1 = compile(&args[1], channel, v)?;
                let x = compile(&args[2], channel, v)?;
                let t = format!("clip((({x})-({edge0}))/(({edge1})-({edge0})),0,1)");
                format!("if(eq({edge0},{edge1}),gte({x},{edge1}),{t}^2*(3-2*{t}))")
            }
            "frac" if args.len() == 1 => {
                let x = compile(&args[0], channel, v)?;
                format!("({x}-floor({x}))")
            }
            "dot" if args.len() == 2 => {
                let width = vector_width(&args[0]);
                if width < 2 || width != vector_width(&args[1]) {
                    return Err("dot requires equally sized vector arguments".into());
                }
                dot_expression(&args[0], &args[1], width, v)?
            }
            "length" if args.len() == 1 => {
                let width = vector_width(&args[0]);
                if width < 2 {
                    return Err("length requires a vector argument".into());
                }
                format!("sqrt({})", dot_expression(&args[0], &args[0], width, v)?)
            }
            "normalize" if args.len() == 1 => {
                let width = vector_width(&args[0]);
                if width < 2 {
                    return Err("normalize requires a vector argument".into());
                }
                let len = format!("sqrt({})", dot_expression(&args[0], &args[0], width, v)?);
                format!("if(gt({len},0),({})/{len},0)", compile(&args[0], channel, v)?)
            }
            "reflect" if args.len() == 2 => {
                let width = vector_width(&args[0]);
                if width < 2 || width != vector_width(&args[1]) {
                    return Err("reflect requires equally sized vector arguments".into());
                }
                let factor = format!("2*{}", dot_expression(&args[1], &args[0], width, v)?);
                format!("({})-({factor})*({})", compile(&args[0], channel, v)?, compile(&args[1], channel, v)?)
            }
            _ => return Err(format!("unsupported shader function: {name}")),
        },
    })
}

fn source_for(v: &Video<'_>) -> Result<String, String> {
    if v.id() == "HlslPixelShaderCodeEffect" {
        return Ok(v.text().to_owned());
    }
    let path = std::path::Path::new(v.text()).canonicalize().map_err(|e| format!("shader file: {e}"))?;
    let metadata = std::fs::metadata(&path).map_err(|e| format!("shader file: {e}"))?;
    if !metadata.is_file() || metadata.len() > 65_536 {
        return Err("shader must be a regular local file no larger than 64 KiB".into());
    }
    use std::io::Read;
    let mut source = String::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(65_537).read_to_string(&mut source))
        .map_err(|e| format!("shader file: {e}"))?;
    if source.len() > 65_536 {
        return Err("shader file exceeds 64 KiB".into());
    }
    Ok(source)
}

pub(super) fn render(out: &mut String, v: &Video<'_>) -> bool {
    let result = (|| -> Result<(), String> {
        let expr = Parser::parse(&source_for(v)?)?;
        let channels = [compile(&expr, 0, v)?, compile(&expr, 1, v)?, compile(&expr, 2, v)?, compile(&expr, 3, v)?];
        let input = v.n(0) * v.scale;
        if input > 0. {
            write!(out, "pad=iw+2*{input}:ih+2*{input}:(ow-iw)/2:(oh-ih)/2:color=black@0,").unwrap();
        }
        write!(
            out,
            "format=gbrap,geq=r='clip(round(({})*255),0,255)':g='clip(round(({})*255),0,255)':b='clip(round(({})*255),0,255)':a='clip(round(({})*255),0,255)':i=bilinear,",
            channels[0], channels[1], channels[2], channels[3]
        )
        .unwrap();
        let output = v.n(1) * v.scale;
        if output > 0. {
            write!(out, "pad=iw+2*{output}:ih+2*{output}:(ow-iw)/2:(oh-ih)/2:color=black@0,").unwrap();
        }
        Ok(())
    })();
    if let Err(error) = result {
        v.fail(error);
    }
    v.n(0) > 0. || v.n(1) > 0.
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_filter_injection() {
        assert!(Parser::parse("return float4(1, 1, 1, 1) | movie=filename;").is_err());
        assert!(Parser::parse("return system(1);").is_err());
        assert!(Parser::parse("return pos.xy < float2(1, 1) ? 1 : 0;").is_err());
        assert!(Parser::parse("return pos.x ? 1;").is_err());
        assert!(Parser::parse("return pos.x = 1;").is_err());
    }

    #[test]
    fn default_source_is_translatable() {
        assert!(Parser::parse(DEFAULT).is_ok());
    }
    #[test]
    fn parses_transformed_sample_coordinates() {
        assert!(Parser::parse(
            "float4 main(float4 pos : SV_POSITION, float4 posScene : SCENE_POSITION, float4 uv : TEXCOORD0) : SV_Target { return InputTexture.Sample(InputSampler, uv.xy + float2(0.1, -0.2)); }",
        )
        .is_ok());
    }

    #[test]
    fn expands_local_vector_arithmetic() {
        assert!(Parser::parse(
            "float4 main(float4 pos : SV_POSITION, float4 posScene : SCENE_POSITION, float4 uv : TEXCOORD0) : SV_Target { float4 color = InputTexture.Sample(InputSampler, uv.xy); return color * float4(0.5, 1, 1, 1); }",
        )
        .is_ok());
    }

    #[test]
    fn renders_scalar_comparisons_and_conditionals() {
        let entry = ENTRIES.iter().find(|entry| entry.name == "HlslPixelShaderCodeEffect").unwrap();
        let mut effect = entry.create();
        effect.text = "float4 main(float4 pos : SV_POSITION, float4 posScene : SCENE_POSITION, float4 uv : TEXCOORD0) : SV_Target { return float4(pos.x >= 30.5 ? 1 : 0, pos.y < 10 ? 0.25 : 0.75, pos.x == 30.5 ? 0.5 : 0, pos.y != 8.5 ? 0.25 : 1); }".into();
        let source = ClipEffect::Standard(Box::new(effect.clone()));
        let project = Project::sample();
        let clip = crate::document::clip(18, "input", 0, 3, ClipKind::Image);
        let video = Video {
            assets: std::path::Path::new("."),
            effect: &effect,
            source: &source,
            project: &project,
            clip: &clip,
            preview: Some(0),
            scale: 1.,
            fps: 25.,
            duration: 0.12,
            width: project.width,
            height: project.height,
            seed: 0,
            is_text: false,
            error: std::cell::RefCell::new(None),
        };
        let mut out = String::new();
        render(&mut out, &video);
        assert!(video.error.borrow().is_none());
        let rendered = std::process::Command::new("ffmpeg").args(["-v","error","-f","lavfi","-i",
            "color=black:s=40x32,format=rgba", "-vf", out.trim_end_matches(','), "-frames:v","1","-pix_fmt","rgba","-f","rawvideo","pipe:1"])
            .output().unwrap();
        assert!(rendered.status.success(), "{}", String::from_utf8_lossy(&rendered.stderr));
        let i = (8 * 40 + 30) * 4;
        assert_eq!(&rendered.stdout[i..i+4], &[255,64,128,255]);
        let vector = Parser::parse("return float4(normalize(float2(3,4)), length(float2(3,4))/5, reflect(float2(0,-1),float2(0,1)).y);").unwrap();
        for channel in 0..4 { compile(&vector, channel, &video).unwrap(); }
        let invalid = Parser::parse("return dot(float2(1,2),float3(1,2,3));").unwrap();
        assert!(compile(&invalid, 0, &video).is_err());
    }

    #[test]
    fn renders_position_inputs() {
        let entry = ENTRIES.iter().find(|entry| entry.name == "HlslPixelShaderCodeEffect").unwrap();
        let mut effect = entry.create();
        effect.text = "float4 main(float4 pos : SV_POSITION, float4 posScene : SCENE_POSITION, float4 uv : TEXCOORD0) : SV_Target { return float4(pos.x / 40, pos.y / 32, posScene.x / 40, posScene.y / 32); }".into();
        let source = ClipEffect::Standard(Box::new(effect.clone()));
        let project = Project::sample();
        let clip = crate::document::clip(18, "input", 0, 3, ClipKind::Image);
        let video = Video {
            assets: std::path::Path::new("."),
            effect: &effect,
            source: &source,
            project: &project,
            clip: &clip,
            preview: Some(0),
            scale: 1.,
            fps: 25.,
            duration: 0.12,
            width: project.width,
            height: project.height,
            seed: 0,
            is_text: false,
            error: std::cell::RefCell::new(None),
        };
        let mut out = String::new();
        assert!(!render(&mut out, &video));
        assert!(video.error.borrow().is_none());
        let rendered = std::process::Command::new("ffmpeg").args(["-v","error","-f","lavfi","-i",
            "color=black:s=40x32,format=rgba", "-vf", out.trim_end_matches(','), "-frames:v","1","-pix_fmt","rgba","-f","rawvideo","pipe:1"])
            .output().unwrap();
        assert!(rendered.status.success(), "{}", String::from_utf8_lossy(&rendered.stderr));
        let i = (8 * 40 + 30) * 4;
        assert_eq!(&rendered.stdout[i..i+4], &[194,68,194,68]);
    }
}
