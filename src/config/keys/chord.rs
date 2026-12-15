use crossterm::event::{KeyCode, KeyEvent, KeyModifiers as Mods};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Chord(KeyCode, Mods);

impl Chord {
    // Crossterm can report Shift+Tab as BackTab, and shifted letters as
    // uppercase characters with or without the SHIFT modifier.
    pub fn event(key: KeyEvent) -> Self {
        let mut mods = key.modifiers;
        let code = match key.code {
            KeyCode::BackTab => {
                mods.insert(Mods::SHIFT);
                KeyCode::Tab
            }
            KeyCode::Char(c) if c != ' ' && !mods.intersects(Mods::CONTROL | Mods::ALT) => {
                let shifted = mods.contains(Mods::SHIFT);
                mods.remove(Mods::SHIFT);
                KeyCode::Char(if shifted { c.to_ascii_uppercase() } else { c })
            }
            KeyCode::Char(c) => KeyCode::Char(c.to_ascii_lowercase()),
            code => code,
        };
        Self(code, mods)
    }

    pub fn parse(text: &str) -> Option<Self> {
        use KeyCode::*;
        let mut rest = text.trim();
        let mut mods = Mods::empty();
        while rest.len() > 1
            && let Some((prefix, tail)) = rest.split_once('+')
        {
            let flag = match prefix.trim().to_ascii_lowercase().as_str() {
                "ctrl" | "control" => Mods::CONTROL,
                "alt" => Mods::ALT,
                "shift" => Mods::SHIFT,
                _ => return None,
            };
            if mods.contains(flag) {
                return None;
            }
            mods.insert(flag);
            rest = tail.trim();
        }
        let code = if rest.len() == 1 && rest.as_bytes()[0].is_ascii_graphic() {
            Char(rest.as_bytes()[0] as char)
        } else {
            match rest.to_ascii_lowercase().as_str() {
                "space" => Char(' '),
                "enter" | "return" => Enter,
                "tab" => Tab,
                "backtab" => BackTab,
                "esc" | "escape" => Esc,
                "delete" | "del" => Delete,
                "backspace" => Backspace,
                "insert" | "ins" => Insert,
                "up" => Up,
                "down" => Down,
                "left" => Left,
                "right" => Right,
                "pageup" | "pgup" => PageUp,
                "pagedown" | "pgdn" => PageDown,
                "home" => Home,
                "end" => End,
                name => F(name
                    .strip_prefix('f')?
                    .parse::<u8>()
                    .ok()
                    .filter(|n| (1..=24).contains(n))?),
            }
        };
        // Shifted punctuation depends on the keyboard layout. Bind the
        // resulting character directly instead of aliasing an unshifted key.
        if mods == Mods::SHIFT && matches!(code,Char(c) if c!=' ' && !c.is_ascii_alphabetic()) {
            return None;
        }
        let chord = Self::event(KeyEvent::new(code, mods));
        (!chord.emergency()).then_some(chord)
    }
    pub(super) fn reserved_in_option(self) -> bool {
        matches!(self.0, KeyCode::Enter | KeyCode::Esc) && self.1.is_empty()
    }

    pub fn emergency(self) -> bool {
        self.1.contains(Mods::CONTROL) && self.0 == KeyCode::Char('c')
    }
    // Only persist keys the config parser can reproduce exactly.
    pub fn config_name(self) -> Option<String> {
        let name = self.format(false);
        (Self::parse(&name) == Some(self)).then_some(name)
    }

    pub fn label(self) -> String {
        self.format(true)
    }

    fn format(self, compact: bool) -> String {
        use KeyCode::*;
        let mut s = String::new();
        for (flag, name) in [
            (Mods::CONTROL, "Ctrl+"),
            (Mods::ALT, "Alt+"),
            (Mods::SHIFT, "Shift+"),
        ] {
            if self.1.contains(flag) {
                s.push_str(name)
            }
        }
        match self.0 {
            Char(' ') => s.push_str("Space"),
            Char(c) => s.push(c),
            Insert if compact => s.push_str("Ins"),
            Delete if compact => s.push_str("Del"),
            Up if compact => s.push('↑'),
            Down if compact => s.push('↓'),
            Left if compact => s.push('←'),
            Right if compact => s.push('→'),
            PageUp if compact => s.push_str("PgUp"),
            PageDown if compact => s.push_str("PgDn"),
            F(n) => s.push_str(&format!("F{n}")),
            code => s.push_str(&format!("{code:?}")),
        }
        s
    }
}
