//! Traduction des touches Slint en séquences d'octets pour le programme du terminal (xterm).

use slint::platform::Key;

/// Modificateurs actifs au moment de l'appui.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

impl Mods {
    /// Paramètre xterm : 1 + Maj(1) + Alt(2) + Ctrl(4). Vaut 1 sans modificateur.
    fn xterm_param(self) -> u8 {
        1 + u8::from(self.shift) + 2 * u8::from(self.alt) + 4 * u8::from(self.ctrl)
    }

    fn any(self) -> bool {
        self.ctrl || self.alt || self.shift
    }
}

/// Touche spéciale reconnue, avec le texte que Slint lui associe.
fn is(text: char, key: Key) -> bool {
    text == char::from(key)
}

/// Séquence `CSI <lettre>` / `SS3 <lettre>` des flèches, Début et Fin.
fn cursor_key(letter: char, mods: Mods, application: bool) -> Vec<u8> {
    if mods.any() {
        format!("\x1b[1;{}{letter}", mods.xterm_param()).into_bytes()
    } else if application {
        format!("\x1bO{letter}").into_bytes()
    } else {
        format!("\x1b[{letter}").into_bytes()
    }
}

/// Séquence `CSI <n> ~` d'Inser, Suppr, Page précédente/suivante et F5-F12.
fn tilde_key(number: u8, mods: Mods) -> Vec<u8> {
    if mods.any() {
        format!("\x1b[{number};{}~", mods.xterm_param()).into_bytes()
    } else {
        format!("\x1b[{number}~").into_bytes()
    }
}

/// F1-F4 : `SS3 P..S`, ou `CSI 1;m P..S` avec modificateurs.
fn function_low(letter: char, mods: Mods) -> Vec<u8> {
    if mods.any() {
        format!("\x1b[1;{}{letter}", mods.xterm_param()).into_bytes()
    } else {
        format!("\x1bO{letter}").into_bytes()
    }
}

/// Caractère de contrôle produit par Ctrl + `c`, s'il existe.
fn control_char(c: char) -> Option<u8> {
    match c {
        'a'..='z' => Some(c as u8 - b'a' + 1),
        'A'..='Z' => Some(c as u8 - b'A' + 1),
        '@' | ' ' | '2' => Some(0),
        '[' | '3' => Some(0x1b),
        '\\' | '4' => Some(0x1c),
        ']' | '5' => Some(0x1d),
        '^' | '6' => Some(0x1e),
        '_' | '7' => Some(0x1f),
        '?' | '8' => Some(0x7f),
        _ => None,
    }
}

/// Octets à envoyer au programme pour une touche, ou `None` si elle ne produit rien
/// (modificateur seul, touche inconnue). `application` : mode curseur d'application (DECCKM).
pub fn encode(text: &str, mods: Mods, application: bool) -> Option<Vec<u8>> {
    let mut chars = text.chars();
    let first = chars.next()?;
    let single = chars.next().is_none();

    if single {
        let special = match first {
            c if is(c, Key::UpArrow) => Some(cursor_key('A', mods, application)),
            c if is(c, Key::DownArrow) => Some(cursor_key('B', mods, application)),
            c if is(c, Key::RightArrow) => Some(cursor_key('C', mods, application)),
            c if is(c, Key::LeftArrow) => Some(cursor_key('D', mods, application)),
            c if is(c, Key::Home) => Some(cursor_key('H', mods, application)),
            c if is(c, Key::End) => Some(cursor_key('F', mods, application)),
            c if is(c, Key::Insert) => Some(tilde_key(2, mods)),
            c if is(c, Key::Delete) => Some(tilde_key(3, mods)),
            c if is(c, Key::PageUp) => Some(tilde_key(5, mods)),
            c if is(c, Key::PageDown) => Some(tilde_key(6, mods)),
            c if is(c, Key::F1) => Some(function_low('P', mods)),
            c if is(c, Key::F2) => Some(function_low('Q', mods)),
            c if is(c, Key::F3) => Some(function_low('R', mods)),
            c if is(c, Key::F4) => Some(function_low('S', mods)),
            c if is(c, Key::F5) => Some(tilde_key(15, mods)),
            c if is(c, Key::F6) => Some(tilde_key(17, mods)),
            c if is(c, Key::F7) => Some(tilde_key(18, mods)),
            c if is(c, Key::F8) => Some(tilde_key(19, mods)),
            c if is(c, Key::F9) => Some(tilde_key(20, mods)),
            c if is(c, Key::F10) => Some(tilde_key(21, mods)),
            c if is(c, Key::F11) => Some(tilde_key(23, mods)),
            c if is(c, Key::F12) => Some(tilde_key(24, mods)),
            c if is(c, Key::Backtab) => Some(b"\x1b[Z".to_vec()),
            c if is(c, Key::Tab) && mods.shift => Some(b"\x1b[Z".to_vec()),
            _ => None,
        };
        if special.is_some() {
            return special;
        }
        // Slint code les modificateurs par des caractères de contrôle (Ctrl = U+0011…) : à écarter
        // avant le traitement des caractères de contrôle réels.
        const MODIFIER_KEYS: [Key; 9] = [
            Key::Shift,
            Key::ShiftR,
            Key::Control,
            Key::ControlR,
            Key::Alt,
            Key::AltGr,
            Key::Meta,
            Key::MetaR,
            Key::CapsLock,
        ];
        if MODIFIER_KEYS.iter().any(|&key| is(first, key)) {
            return None;
        }
        let alt_prefix = |mut bytes: Vec<u8>| {
            if mods.alt {
                bytes.insert(0, 0x1b);
            }
            bytes
        };
        match first {
            c if is(c, Key::Return) => return Some(alt_prefix(vec![b'\r'])),
            c if is(c, Key::Tab) => return Some(alt_prefix(vec![b'\t'])),
            c if is(c, Key::Backspace) => return Some(alt_prefix(vec![0x7f])),
            c if is(c, Key::Escape) => return Some(alt_prefix(vec![0x1b])),
            // Autres touches de Slint (modificateurs, Verr. Maj…) : zone d'usage privé.
            c if ('\u{e000}'..='\u{f8ff}').contains(&c) => return None,
            _ => {}
        }
        if mods.ctrl {
            if let Some(code) = control_char(first) {
                return Some(alt_prefix(vec![code]));
            }
        }
        if first.is_control() {
            // Le clavier a déjà produit le caractère de contrôle (Ctrl+lettre).
            return Some(alt_prefix(first.to_string().into_bytes()));
        }
    }

    if text.chars().any(|c| ('\u{e000}'..='\u{f8ff}').contains(&c)) {
        return None;
    }
    let mut bytes = text.as_bytes().to_vec();
    if mods.alt {
        bytes.insert(0, 0x1b);
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(key: Key) -> String {
        char::from(key).to_string()
    }

    const NONE: Mods = Mods {
        ctrl: false,
        alt: false,
        shift: false,
    };

    #[test]
    fn plain_text_is_utf8() {
        assert_eq!(encode("a", NONE, false), Some(b"a".to_vec()));
        assert_eq!(encode("é", NONE, false), Some("é".as_bytes().to_vec()));
    }

    #[test]
    fn arrows_follow_application_mode() {
        assert_eq!(encode(&key(Key::UpArrow), NONE, false), Some(b"\x1b[A".to_vec()));
        assert_eq!(encode(&key(Key::UpArrow), NONE, true), Some(b"\x1bOA".to_vec()));
        assert_eq!(
            encode(&key(Key::LeftArrow), NONE, false),
            Some(b"\x1b[D".to_vec())
        );
    }

    #[test]
    fn modified_arrows_use_xterm_parameter() {
        let ctrl = Mods { ctrl: true, ..NONE };
        assert_eq!(
            encode(&key(Key::RightArrow), ctrl, false),
            Some(b"\x1b[1;5C".to_vec())
        );
        let shift_alt = Mods {
            shift: true,
            alt: true,
            ctrl: false,
        };
        assert_eq!(
            encode(&key(Key::LeftArrow), shift_alt, true),
            Some(b"\x1b[1;4D".to_vec())
        );
    }

    #[test]
    fn ctrl_letters_become_control_characters() {
        let ctrl = Mods { ctrl: true, ..NONE };
        assert_eq!(encode("c", ctrl, false), Some(vec![3]));
        assert_eq!(encode("D", ctrl, false), Some(vec![4]));
        assert_eq!(encode("\u{3}", ctrl, false), Some(vec![3]));
        assert_eq!(encode("[", ctrl, false), Some(vec![0x1b]));
        assert_eq!(encode(" ", ctrl, false), Some(vec![0]));
    }

    #[test]
    fn alt_prefixes_escape() {
        let alt = Mods { alt: true, ..NONE };
        assert_eq!(encode("b", alt, false), Some(b"\x1bb".to_vec()));
        assert_eq!(
            encode(&key(Key::Backspace), alt, false),
            Some(b"\x1b\x7f".to_vec())
        );
    }

    #[test]
    fn editing_keys() {
        assert_eq!(encode(&key(Key::Return), NONE, false), Some(b"\r".to_vec()));
        assert_eq!(encode(&key(Key::Tab), NONE, false), Some(b"\t".to_vec()));
        assert_eq!(
            encode(&key(Key::Tab), Mods { shift: true, ..NONE }, false),
            Some(b"\x1b[Z".to_vec())
        );
        assert_eq!(encode(&key(Key::Backspace), NONE, false), Some(vec![0x7f]));
        assert_eq!(encode(&key(Key::Escape), NONE, false), Some(vec![0x1b]));
        assert_eq!(encode(&key(Key::Delete), NONE, false), Some(b"\x1b[3~".to_vec()));
        assert_eq!(encode(&key(Key::Home), NONE, false), Some(b"\x1b[H".to_vec()));
        assert_eq!(encode(&key(Key::End), NONE, true), Some(b"\x1bOF".to_vec()));
        assert_eq!(encode(&key(Key::PageUp), NONE, false), Some(b"\x1b[5~".to_vec()));
        assert_eq!(
            encode(&key(Key::PageDown), NONE, false),
            Some(b"\x1b[6~".to_vec())
        );
        assert_eq!(encode(&key(Key::Insert), NONE, false), Some(b"\x1b[2~".to_vec()));
    }

    #[test]
    fn function_keys() {
        assert_eq!(encode(&key(Key::F1), NONE, false), Some(b"\x1bOP".to_vec()));
        assert_eq!(encode(&key(Key::F4), NONE, false), Some(b"\x1bOS".to_vec()));
        assert_eq!(encode(&key(Key::F5), NONE, false), Some(b"\x1b[15~".to_vec()));
        assert_eq!(encode(&key(Key::F12), NONE, false), Some(b"\x1b[24~".to_vec()));
        assert_eq!(
            encode(&key(Key::F1), Mods { ctrl: true, ..NONE }, false),
            Some(b"\x1b[1;5P".to_vec())
        );
    }

    #[test]
    fn lone_modifiers_produce_nothing() {
        assert_eq!(encode(&key(Key::Control), NONE, false), None);
        assert_eq!(encode(&key(Key::Shift), NONE, false), None);
        assert_eq!(encode("", NONE, false), None);
    }
}
