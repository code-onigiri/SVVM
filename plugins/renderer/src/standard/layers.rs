use super::*;

pub(super) fn render(out: &mut String, v: &Video<'_>) -> bool {
    if v.id() == "ComicBalloonEffect" {
        comic_balloon(out, v);
        return false;
    }
    if v.text().trim().is_empty() {
        return false;
    }
    let (media, width, height) = match v.media() {
        Ok(media) => media,
        Err(error) => {
            v.fail(error);
            return false;
        }
    };
    let id = v.seed;
    match v.id() {
        "BackgroundImageEffect" | "TextureEffect" => {
            let bg = v.id() == "BackgroundImageEffect";
            let (px, py) = if bg {
                (v.extent(7).max(v.extent(8)).ceil(), v.extent(5).max(v.extent(6)).ceil())
            } else { (0., 0.) };
            if px > 0. || py > 0. {
                write!(out, "format=rgba,pad=iw+2*{px}:ih+2*{py}:{px}:{py}:color=black@0,").unwrap();
            }
            // Sample the repeating source directly; never allocate a zoomed mosaic.
            let x = if !bg && v.on(6) { "W-X-1" } else { "X" };
            let angle = if bg { "0".into() } else { v.p(3) };
            let zoom = v.p(if bg { 3 } else { 2 });
            let setup = format!("st(0,{x}+0.5-{px}-({}));st(1,Y+0.5-{py}-({}));st(2,({angle})*PI/180);st(3,100/max(0.1,({zoom}))/{});", v.px(0), v.px(1), v.scale);
            write!(out,"format=rgba,split=3[base{id}][xsrc{id}][ysrc{id}];").unwrap();
            for (axis, coord, size, margin) in [
                ("x", "ld(0)*cos(ld(2))+ld(1)*sin(ld(2))", width, if bg { v.px(7) } else { "0".into() }),
                ("y", "ld(1)*cos(ld(2))-ld(0)*sin(ld(2))", height, if bg { v.px(5) } else { "0".into() }),
            ] {
                write!(out,"[{axis}src{id}]format=gray16le,geq=lum='{setup}mod(mod(floor(({coord})*ld(3)+({margin})/{}),{size})+{size},{size})':i=nearest[{axis}map{id}];",v.scale).unwrap();
            }
            write!(out,"{media},format=rgba[tile{id}];[tile{id}][xmap{id}][ymap{id}]remap=fill=black@0,format=rgba").unwrap();
            if bg {
                write!(out,",format=gbrap,geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='alpha(X,Y)*({})/100*between(X,{px}-({}),W-1-{px}+({}))*between(Y,{py}-({}),H-1-{py}+({}))':i=nearest[trim{id}];[trim{id}][base{id}]overlay=format=rgb,",v.p(2),v.px(7),v.px(8),v.px(5),v.px(6)).unwrap();
                return px > 0. || py > 0.;
            }
            write!(out,",split[color{id}][mask{id}];[mask{id}]alphaextract[a{id}];[base{id}]alphaextract[b{id}];[a{id}][b{id}]blend=all_mode=multiply[alpha{id}];[color{id}][alpha{id}]alphamerge,").unwrap();
        }
        "DisplacementMapEffect" => {
            write!(
                out,
                "format=rgba,split[ref{id}][plane{id}];{media}[mapin{id}];[mapin{id}][ref{id}]scale=rw:rh,format=gray,"
            )
            .unwrap();
            if (12..20).any(|i| v.animated(i) || v.n(i) != v.effect.entry.spec.params[i].default) {
                let wrap = |s: &str, w: &str, i| match v.n(i) as u8 {
                    0 => format!("clip({s},0,{w}-1)"),
                    1 => format!("mod(mod({s},{w})+{w},{w})"),
                    _ => format!("{w}-1-abs(mod(mod({s},2*{w})+2*{w},2*{w})-{w}+1)"),
                };
                let flip = if v.on(17) { -1 } else { 1 };
                let x = wrap(
                    &format!("W/2+{flip}*(ld(5)*cos(ld(7))+ld(6)*sin(ld(7)))/max(0.001,ld(8)*(1-max(0,ld(9))))"),
                    "W",
                    18,
                );
                let y = wrap("H/2+(ld(6)*cos(ld(7))-ld(5)*sin(ld(7)))/max(0.001,ld(8)*(1+min(0,ld(9))))", "H", 19);
                write!(out,"geq=lum='st(5,X-W/2-({}));st(6,Y-H/2-({}));st(7,({})*PI/180);st(8,({})/100);st(9,({})/100);lum({x},{y})':i=nearest,",v.px(12),v.px(13),v.p(15),v.p(14),v.p(16)).unwrap();
            }
            if v.animated(3) {
                crate::export::animated_blur(out, id, 0, &v.px(3), "steps=2");
            } else if v.n(3) > 0. {
                write!(out, "gblur=sigma={}:steps=2,", v.px(3)).unwrap();
            }
            if v.on(6) {
                write!(out, "format=rgba[pattern{id}];[plane{id}]nullsink;[pattern{id}]null,").unwrap();
                return false;
            }
            let mode = match v.n(0) {
                0. => 0,
                1. => 1,
                2. => 2,
                mode => {
                    v.fail(format!("DisplacementMapEffect mode {mode} is unsupported"));
                    return false;
                }
            };
            let (x, y) = match mode {
                1 => (v.p(7), v.p(8)),
                2 => (v.p(11), String::new()),
                _ => (v.px(1), v.px(2)),
            };
            let [sx, sy] = coordinates(mode, &x, &y, &v.px(9), &v.px(10));
            write!(out, "format=gray16le,split[xsrc{id}][ysrc{id}];").unwrap();
            for (axis, coord) in [("x", sx), ("y", sy)] {
                write!(out,"[{axis}src{id}]geq=lum='st(9,(lum(X,Y)-32768)/32768);clip(round({coord}),0,65535)':i=nearest[{axis}map{id}];").unwrap();
            }
            write!(out, "[plane{id}][xmap{id}][ymap{id}]remap=fill=black@0,").unwrap();
        }
        "InOutTransitionEffect" => {
            let duration = v.n(8);
            if duration == 0. || (!v.on(4) && !v.on(6)) {
                return false;
            }
            let t = v.seconds();
            let enter = if v.on(4) { format!("clip({t}/{duration},0,1)") } else { "1".into() };
            let exit = if v.on(6) { format!("clip(({}-{t})/{duration},0,1)", v.duration) } else { "1".into() };
            let map = |invert| if invert { "255-lum(X,Y)" } else { "lum(X,Y)" };
            let threshold = format!("if(lte({enter},{exit}),{},{})", map(v.on(5)), map(v.on(7)));
            let tolerance = format!("(abs({})*2.55+1)", v.p(0));
            let angle = v.time(&v.p(1), "t");
            let progress =
                entrance::eased_remaining(&format!("min({enter},{exit})"), v.n(9) as usize, v.n(10) as usize);
            let scale = if !v.on(2) {
                "rw:rh"
            } else if v.on(3) {
                "rw:rh:force_original_aspect_ratio=increase"
            } else {
                "rw:rh:force_original_aspect_ratio=decrease"
            };
            write!(out,"format=rgba,split=3[base{id}][blank{id}][ref{id}];[blank{id}]colorchannelmixer=aa=0[clear{id}];{media},rotate='({angle})*PI/180'[map{id}];[map{id}][ref{id}]scale={scale},format=gray,geq=lum='clip(255*(0.5+((255+{tolerance})*(1-({progress}))-({threshold})-{tolerance}/2)/{tolerance}),0,255)'[cover{id}];[base{id}]split[orig{id}][canvas{id}];[canvas{id}]format=gray,lut=y=0[bg{id}];[bg{id}][cover{id}]overlay=x=(W-w)/2:y=(H-h)/2:format=auto,format=gray[mask{id}];[clear{id}][orig{id}][mask{id}]maskedmerge,").unwrap();
        }
        _ => unreachable!(),
    }
    false
}

fn comic_balloon(out: &mut String, v: &Video<'_>) {
    let id = v.seed;
    // Measure and paint only the alpha mask at reduced resolution. Keep the
    // original ink at full resolution, including antialiasing and decorations.
    let step = (v.width.max(v.height) as f32 * v.scale / 960.).ceil().max(1.);
    let unit = v.scale / step;
    let pad = v.n(0) * unit;
    let stroke = v.n(1) * unit;
    let lines = v.n(2).round();
    let tail = pad.max(12. * unit);
    write!(out, "format=rgba,split=3[ink{id}][ref{id}][mask{id}];[mask{id}]alphaextract,\
        scale=ceil(iw/{step}):ceil(ih/{step}):flags=area,format=gray,geq=lum='").unwrap();

    // Cache the ink rectangle once per row (geq registers are slice-local).
    // 3,4: center x and half width; 5,6: y relative to center and bottom.
    let edge = |axis, end| crate::export::ink_edge(axis, end).replace("alphasum", "lumsum");
    write!(out, "if(eq(X,0),st(8,gt(lumsum(W-1,H-1),0));\
        st(3,{});st(4,({}-ld(3))/2);st(3,ld(3)+ld(4));\
        st(5,{});st(6,{});st(7,max(0,max(ld(5)-Y-0.5,Y+0.5-ld(6)))^2);\
        st(5,Y+0.5-(ld(5)+ld(6))/2);st(6,Y+0.5-ld(6)-{pad}));",
        edge('W', false), edge('W', true), edge('H', false), edge('H', true)).unwrap();

    // Signed distance to a rounded rectangle joined to a slanted triangular tail.
    write!(out, "if(ld(8),st(0,X+0.5-ld(3));\
        st(1,sqrt(max(0,abs(ld(0))-ld(4))^2+ld(7))-{pad});\
        if(gte(ld(6),0),st(1,min(ld(1),abs(ld(0)-0.25*ld(4)-0.4*ld(6))+0.6*(ld(6)-{tail}))));").unwrap();

    // One palette index per pixel: 0 transparent, 127 line, 255 fill.
    // Vary ray tips by sector, not by frame or render order.
    let rays = if lines == 0. {
        "0".to_owned()
    } else {
        format!("(st(2,{lines}*(atan2(ld(5),ld(0))/(2*PI)+0.5));\
            127*lt(abs(mod(ld(2),1)-0.5),min(0.34,\
            (ld(1)-{stroke}-{tail}*(0.7+mod(floor(ld(2))*0.618034,1)*2))/max(W,H)*0.85)))")
    };
    let body = if stroke == 0. {
        "if(lte(ld(1),0),255,0)".to_owned()
    } else {
        format!("127*clip({stroke}+0.5-ld(1),0,1)+128*clip(0.5-ld(1),0,1)")
    };
    write!(out, "if(gt(ld(1),{stroke}+0.5),{rays},{body}),0)':i=nearest,\
        split=4[g{id}][b{id}][r{id}][a{id}];").unwrap();
    let fill = v.color().to_be_bytes();
    let line = v.color2().to_be_bytes();
    for (name, i) in [('g', 2), ('b', 3), ('r', 1), ('a', 0)] {
        let (a, b) = (line[i], fill[i]);
        let low = if i == 0 { format!("val*{a}/127") } else { a.to_string() };
        write!(out, "[{name}{id}]lut=y='if(lte(val,127),{low},{a}+({b}-{a})*(val-127)/128)'[c{name}{id}];").unwrap();
    }
    write!(out, "[cg{id}][cb{id}][cr{id}][ca{id}]mergeplanes=0x00102030:gbrap[comic{id}];\
        [comic{id}][ref{id}]scale=rw:rh:flags=bilinear,format=rgba[balloon{id}];\
        [balloon{id}][ink{id}]overlay=format=rgb:alpha=straight,").unwrap();
}

#[test]
fn comic_balloon_follows_caption_ink_and_keeps_glyphs_in_front() {
    let assets = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("comic.png")).unwrap();
    let path = assets.0.join("caption.png");
    let mut project = Project::sample();
    project.width = 480;
    project.height = 240;
    project.background_argb = 0xff000000;
    project.tracks.truncate(1);
    project.tracks[0].kind = crate::document::TrackKind::Text;
    let mut clip = crate::document::clip(1, "I", 0, 10, ClipKind::Text);
    clip.text_style = Some(crate::document::TextStyle {
        font_size: 36, fill: 0xff0000, outline_width: 0, ..Default::default()
    });
    let mut effect = ENTRIES.iter().find(|entry| entry.name == "ComicBalloonEffect").unwrap().create();
    effect.color2 = Some(0xff00ff00);
    clip.effects = vec![ClipEffect::Standard(Box::new(effect))];
    project.tracks[0].clips = vec![clip];
    let mut render = |caption: &str| {
        project.tracks[0].clips[0].name = caption.into();
        crate::export::render_preview_frame(&project, 4, &path, false).unwrap();
        image::open(&path).unwrap().to_rgb8()
    };
    let short = render("I");
    let long = render("MMMMMMM");
    let white = |image: &image::RgbImage| image.pixels().filter(|p| p[2] > 200).count();
    assert!(white(&short) > 500 && white(&long) > 2 * white(&short));
    assert!(long.pixels().any(|p| p[0] > 200 && p[1] < 50));
    assert!(short.rows().take(15).flatten().any(|p| p[1] > 200 && p[0] < 50));
}

// Inverse sampling shared by bitmap and noise maps. ld(9) is the signed map value.
pub(super) fn coordinates(mode: u8, x: &str, y: &str, cx: &str, cy: &str) -> [String; 2] {
    let (u, w) = (format!("(X-W/2-({cx}))"), format!("(Y-H/2-({cy}))"));
    match mode {
        1 => [
            format!("X-{u}+{u}/max(0.001,1+(({x})/100-1)*ld(9))"),
            format!("Y-{w}+{w}/max(0.001,1+(({y})/100-1)*ld(9))"),
        ],
        2 => {
            let a = format!("(({x})*ld(9)*PI/180)");
            [format!("X-{u}+{u}*cos({a})+{w}*sin({a})"), format!("Y-{w}-{u}*sin({a})+{w}*cos({a})")]
        }
        _ => [format!("X+({x})*ld(9)"), format!("Y+({y})*ld(9)")],
    }
}
