use serde::Deserialize;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub key: String,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Binding {
    pub fn parse(value: &str) -> Result<Self, String> {
        let mut binding = Self { key: String::new(), ctrl: false, shift: false, alt: false };
        for part in value.split('+') {
            let part = part.trim().to_ascii_lowercase();
            if part.is_empty() { return Err(format!("Invalid shortcut: {value}")); }
            match part.as_str() {
                "ctrl" | "control" | "cmd" | "command" => {
                    if binding.ctrl { return Err(format!("Duplicate modifier in shortcut: {value}")); }
                    binding.ctrl = true;
                }
                "shift" => {
                    if binding.shift { return Err(format!("Duplicate modifier in shortcut: {value}")); }
                    binding.shift = true;
                }
                "alt" | "option" => {
                    if binding.alt { return Err(format!("Duplicate modifier in shortcut: {value}")); }
                    binding.alt = true;
                }
                _ if binding.key.is_empty() => binding.key = part,
                _ => return Err(format!("Invalid shortcut: {value}")),
            }
        }
        if binding.key.is_empty() { return Err(format!("Missing key in shortcut: {value}")); }
        Ok(binding)
    }

    pub fn label(&self) -> String {
        let mut parts = Vec::with_capacity(4);
        if self.ctrl { parts.push("Ctrl".to_owned()); }
        if self.shift { parts.push("Shift".to_owned()); }
        if self.alt { parts.push("Alt".to_owned()); }
        parts.push(match self.key.as_str() {
            "delete" => "Delete".to_owned(),
            "backspace" => "Backspace".to_owned(),
            "space" => "Space".to_owned(),
            key => key.to_ascii_uppercase(),
        });
        parts.join("+")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SpeakerKey {
    key: SpeakerButton,
    ctrl: bool,
    alt: bool,
    shift: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum SpeakerButton { Alphanumeric(u8), Function(u8) }

impl SpeakerKey {
    pub fn alphanumeric(self) -> Option<(u8, bool, bool, bool)> {
        let SpeakerButton::Alphanumeric(c) = self.key else { return None };
        Some((c, self.ctrl, self.alt, self.shift))
    }

    // WindowsBase Key values, not Win32 virtual-key codes.
    pub fn wpf(self) -> (u8, u8) {
        let code = match self.key {
            SpeakerButton::Alphanumeric(c) if c.is_ascii_digit() => 34 + (c - b'0'),
            SpeakerButton::Alphanumeric(c) => 44 + (c - b'a'),
            SpeakerButton::Function(n) => 89 + n,
        };
        (code, self.alt as u8 | (self.ctrl as u8) << 1 | (self.shift as u8) << 2)
    }

    pub fn from_wpf(code: u8, modifiers: u8) -> Option<Self> {
        if modifiers > 7 { return None; }
        let key = match code {
            34..=43 if modifiers & 3 != 0 => SpeakerButton::Alphanumeric(b'0' + (code - 34)),
            44..=69 if modifiers & 3 != 0 => SpeakerButton::Alphanumeric(b'a' + (code - 44)),
            90..=113 => SpeakerButton::Function(code - 89),
            _ => return None,
        };
        Some(Self { key, ctrl: modifiers & 2 != 0, shift: modifiers & 4 != 0, alt: modifiers & 1 != 0 })
    }

    pub fn new(key: &str, ctrl: bool, alt: bool, shift: bool) -> Option<Self> {
        let key = match key.as_bytes() {
            [c] if c.is_ascii_alphanumeric() && (ctrl || alt) => SpeakerButton::Alphanumeric(c.to_ascii_lowercase()),
            [b'f' | b'F', ..] => {
                let number = key[1..].parse::<u8>().ok()?;
                if !(1..=24).contains(&number) { return None; }
                SpeakerButton::Function(number)
            }
            _ => return None,
        };
        Some(Self { key, ctrl, alt, shift })
    }

    pub fn label(self) -> String {
        let key = match self.key {
            SpeakerButton::Alphanumeric(c) => char::from(c).to_string(),
            SpeakerButton::Function(n) => format!("f{n}"),
        };
        Binding { key, ctrl: self.ctrl, alt: self.alt, shift: self.shift }.label()
    }
}

impl std::str::FromStr for SpeakerKey {
    type Err = String;
    fn from_str(text: &str) -> Result<Self, String> {
        let b = Binding::parse(text)?;
        Self::new(&b.key, b.ctrl, b.alt, b.shift)
            .ok_or_else(|| "Ctrl または Alt と英数字の組み合わせ、もしくは F1〜F24 を指定してください。".into())
    }
}

impl TryFrom<String> for SpeakerKey {
    type Error = String;
    fn try_from(value: String) -> Result<Self, String> { value.parse() }
}

impl From<SpeakerKey> for String {
    fn from(key: SpeakerKey) -> Self { key.label() }
}
