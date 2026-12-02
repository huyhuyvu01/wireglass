use gpui::{Keystroke, Modifiers};
use std::collections::BTreeMap;

const CONTROL: u8 = 0xe0;
const SHIFT: u8 = 0xe1;
const OPTION: u8 = 0xe2;
const COMMAND: u8 = 0xe3;

#[derive(Default)]
pub struct Keyboard {
    held: BTreeMap<u8, bool>,
    report: Vec<u8>,
}

impl Keyboard {
    pub fn press(&mut self, key: &Keystroke, modifiers: Modifiers) -> Option<Vec<u8>> {
        let (usage, shifted_symbol) = key_usage(&key.key)?;
        let uppercase = key
            .key_char
            .as_ref()
            .is_some_and(|character| matches!(character.as_bytes(), [b'A'..=b'Z']));
        self.held
            .entry(usage)
            .or_insert((shifted_symbol || uppercase) && !modifiers.shift);
        self.update(modifiers)
    }

    pub fn release(&mut self, key: &Keystroke, modifiers: Modifiers) -> Option<Vec<u8>> {
        let (usage, _) = key_usage(&key.key)?;
        self.held.remove(&usage)?;
        self.update(modifiers)
    }

    pub fn update(&mut self, modifiers: Modifiers) -> Option<Vec<u8>> {
        let mut report: Vec<_> = self.held.keys().copied().collect();
        for (pressed, usage) in [
            (modifiers.control, CONTROL),
            (
                modifiers.shift || self.held.values().any(|shift| *shift),
                SHIFT,
            ),
            (modifiers.alt, OPTION),
            (modifiers.platform, COMMAND),
        ] {
            if pressed {
                report.push(usage);
            }
        }
        if report == self.report {
            return None;
        }
        self.report = report.clone();
        Some(report)
    }

    pub fn clear(&mut self) -> Option<Vec<u8>> {
        self.held.clear();
        self.update(Modifiers::none())
    }
}

fn key_usage(key: &str) -> Option<(u8, bool)> {
    // GPUI can report a shifted symbol as the key name, particularly on X11.
    // Match both names to the same US keyboard usage for press and release.
    let paired = [
        (b"1234567890".as_slice(), b"!@#$%^&*()".as_slice(), 0x1e),
        (b"-=[]\\".as_slice(), b"_+{}|".as_slice(), 0x2d),
        (b";'`,./".as_slice(), b":\"~<>?".as_slice(), 0x33),
    ];
    if let [character] = key.as_bytes() {
        let letter = character.to_ascii_lowercase();
        if letter.is_ascii_lowercase() {
            return Some((0x04 + letter - b'a', character.is_ascii_uppercase()));
        }
        for (base, shifted, first) in paired {
            if let Some(index) = base.iter().position(|candidate| candidate == character) {
                return Some((first + index as u8, false));
            }
            if let Some(index) = shifted.iter().position(|candidate| candidate == character) {
                return Some((first + index as u8, true));
            }
        }
    }
    let usage = match key {
        "enter" | "return" => 0x28,
        "escape" => 0x29,
        "backspace" => 0x2a,
        "tab" => 0x2b,
        "space" | " " => 0x2c,
        "insert" => 0x49,
        "home" => 0x4a,
        "pageup" => 0x4b,
        "delete" => 0x4c,
        "end" => 0x4d,
        "pagedown" => 0x4e,
        "right" => 0x4f,
        "left" => 0x50,
        "down" => 0x51,
        "up" => 0x52,
        _ => match key.strip_prefix('f')?.parse::<u8>().ok()? {
            number @ 1..=12 => 0x3a + number - 1,
            number @ 13..=24 => 0x68 + number - 13,
            _ => return None,
        },
    };
    Some((usage, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_other_keys_held_and_ignores_host_repeat() {
        let mut keyboard = Keyboard::default();
        let neutral = Modifiers::none();
        let a = Keystroke::parse("a").unwrap();
        let right = Keystroke::parse("right").unwrap();
        assert_eq!(keyboard.press(&a, neutral), Some(vec![0x04]));
        assert_eq!(keyboard.press(&a, neutral), None);
        assert_eq!(keyboard.press(&right, neutral), Some(vec![0x04, 0x4f]));
        assert_eq!(keyboard.release(&a, neutral), Some(vec![0x4f]));
        assert_eq!(keyboard.clear(), Some(vec![]));
        assert_eq!(keyboard.release(&right, neutral), None);
    }

    #[test]
    fn releases_a_shifted_symbol_even_if_shift_was_released_first() {
        let mut keyboard = Keyboard::default();
        let neutral = Modifiers::none();
        let shift = Modifiers {
            shift: true,
            ..neutral
        };
        let exclamation = Keystroke::parse("!").unwrap();
        let one = Keystroke::parse("1").unwrap();
        assert_eq!(keyboard.update(shift), Some(vec![SHIFT]));
        assert_eq!(keyboard.press(&exclamation, shift), Some(vec![0x1e, SHIFT]));
        assert_eq!(keyboard.update(neutral), Some(vec![0x1e]));
        assert_eq!(keyboard.release(&one, neutral), Some(vec![]));
    }
}
