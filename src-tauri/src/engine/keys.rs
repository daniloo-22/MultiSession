//! Nomi dei tasti per press_key: "Enter", "ctrl+a", "shift+Tab", "ArrowDown"…

pub struct KeySpec {
    /// Valore DOM `key`
    pub key: String,
    /// Valore DOM `code`
    pub code: String,
    pub vk: u32,
    /// Testo prodotto dal tasto (vuoto per i tasti di controllo)
    pub text: String,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
}

impl KeySpec {
    /// Maschera dei modificatori del DevTools Protocol: Alt=1, Ctrl=2, Meta=4, Shift=8.
    pub fn cdp_modifiers(&self) -> u32 {
        (self.alt as u32) | ((self.ctrl as u32) << 1) | ((self.meta as u32) << 2) | ((self.shift as u32) << 3)
    }
}

pub fn parse(combo: &str) -> Result<KeySpec, String> {
    let parts: Vec<&str> = combo.split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
    let Some((key_part, mods)) = parts.split_last() else {
        return Err(format!("tasto non valido: \"{combo}\""));
    };
    let (mut ctrl, mut shift, mut alt, mut meta) = (false, false, false, false);
    for m in mods {
        match m.to_lowercase().as_str() {
            "ctrl" | "control" => ctrl = true,
            "shift" => shift = true,
            "alt" => alt = true,
            "meta" | "cmd" | "win" => meta = true,
            _ => return Err(format!("modificatore sconosciuto: \"{m}\"")),
        }
    }
    let named: Option<(&str, &str, u32, &str)> = match key_part.to_lowercase().as_str() {
        "enter" | "return" => Some(("Enter", "Enter", 13, "\r")),
        "tab" => Some(("Tab", "Tab", 9, "")),
        "esc" | "escape" => Some(("Escape", "Escape", 27, "")),
        "backspace" => Some(("Backspace", "Backspace", 8, "")),
        "delete" | "del" => Some(("Delete", "Delete", 46, "")),
        "space" => Some((" ", "Space", 32, " ")),
        "arrowup" | "up" => Some(("ArrowUp", "ArrowUp", 38, "")),
        "arrowdown" | "down" => Some(("ArrowDown", "ArrowDown", 40, "")),
        "arrowleft" | "left" => Some(("ArrowLeft", "ArrowLeft", 37, "")),
        "arrowright" | "right" => Some(("ArrowRight", "ArrowRight", 39, "")),
        "home" => Some(("Home", "Home", 36, "")),
        "end" => Some(("End", "End", 35, "")),
        "pageup" => Some(("PageUp", "PageUp", 33, "")),
        "pagedown" => Some(("PageDown", "PageDown", 34, "")),
        _ => None,
    };
    let (key, code, vk, mut text) = if let Some((k, c, v, t)) = named {
        (k.to_string(), c.to_string(), v, t.to_string())
    } else if let Some(n) = key_part.strip_prefix(['F', 'f']).and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=12).contains(n)) {
        (format!("F{n}"), format!("F{n}"), 111 + n, String::new())
    } else {
        let mut chars = key_part.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return Err(format!("tasto sconosciuto: \"{key_part}\""));
        };
        let upper = c.to_ascii_uppercase();
        let (code, vk) = if c.is_ascii_alphabetic() {
            (format!("Key{upper}"), upper as u32)
        } else if c.is_ascii_digit() {
            (format!("Digit{c}"), c as u32)
        } else {
            (String::new(), 0)
        };
        let shown = if shift && c.is_ascii_alphabetic() { upper } else { c };
        (shown.to_string(), code, vk, shown.to_string())
    };
    // Con Ctrl/Alt/Meta il tasto è una scorciatoia, non scrive testo.
    if ctrl || alt || meta {
        text.clear();
    }
    Ok(KeySpec { key, code, vk, text, ctrl, shift, alt, meta })
}
