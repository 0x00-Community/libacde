use super::desktop::acompositor_desktop_v1::Modifier;

pub fn parse(combo: &str) -> Result<(Modifier, u32), String> {
    let mut parts: Vec<&str> = combo.split('+').map(str::trim).collect();
    let last = parts.pop().filter(|key| !key.is_empty()).ok_or_else(|| format!("shortcut {combo}: no key"))?;
    if parts.is_empty() && modifier(last) == Some(Modifier::Super) {
        return Ok((Modifier::Super, 0));
    }
    let modifiers = parts
        .iter()
        .try_fold(Modifier::empty(), |all, name| modifier(name).map(|one| all | one).ok_or_else(|| format!("shortcut {combo}: unknown modifier {name}")))?;
    let key = evdev(last).ok_or_else(|| format!("shortcut {combo}: unknown key {last}"))?;
    Ok((modifiers, key))
}

fn modifier(name: &str) -> Option<Modifier> {
    match name.to_ascii_lowercase().as_str() {
        "shift" => Some(Modifier::Shift),
        "ctrl" | "control" | "mod" => Some(Modifier::Control),
        "alt" => Some(Modifier::Alt),
        "super" | "meta" | "logo" => Some(Modifier::Super),
        _ => None,
    }
}

fn evdev(name: &str) -> Option<u32> {
    const LETTERS: [u32; 26] = [30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17, 45, 21, 44];
    const DIGITS: [u32; 10] = [11, 2, 3, 4, 5, 6, 7, 8, 9, 10];
    const FUNCTION: [u32; 12] = [59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 87, 88];
    let lower = name.to_ascii_lowercase();
    let mut chars = lower.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_ascii_lowercase() {
            return Some(LETTERS[(c as u8 - b'a') as usize]);
        }
        if c.is_ascii_digit() {
            return Some(DIGITS[(c as u8 - b'0') as usize]);
        }
    }
    if let Some(n) = lower.strip_prefix('f').and_then(|n| n.parse::<usize>().ok()).filter(|n| (1..=12).contains(n)) {
        return Some(FUNCTION[n - 1]);
    }
    Some(match lower.as_str() {
        "escape" | "esc" => 1,
        "minus" | "-" => 12,
        "equal" | "=" => 13,
        "backspace" => 14,
        "tab" => 15,
        "bracketleft" | "[" => 26,
        "bracketright" | "]" => 27,
        "enter" | "return" => 28,
        "semicolon" | ";" => 39,
        "apostrophe" | "'" => 40,
        "grave" | "`" => 41,
        "backslash" | "\\" => 43,
        "comma" | "," => 51,
        "period" | "." => 52,
        "slash" | "/" => 53,
        "space" => 57,
        "print" | "printscreen" => 99,
        "home" => 102,
        "up" | "arrowup" => 103,
        "pageup" => 104,
        "left" | "arrowleft" => 105,
        "right" | "arrowright" => 106,
        "end" => 107,
        "down" | "arrowdown" => 108,
        "pagedown" => 109,
        "insert" => 110,
        "delete" => 111,
        "xf86audiomute" => 113,
        "xf86audiolowervolume" => 114,
        "xf86audioraisevolume" => 115,
        "xf86audionext" => 163,
        "xf86audioplay" | "xf86audiopause" => 164,
        "xf86audioprev" => 165,
        "xf86audiostop" => 166,
        "xf86monbrightnessdown" => 224,
        "xf86monbrightnessup" => 225,
        "xf86audiomicmute" => 248,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_combination_is_the_compositor_modifiers_and_an_evdev_key() {
        assert_eq!(parse("super+h"), Ok((Modifier::Super, 35)));
        assert_eq!(parse("Ctrl + Shift + F5"), Ok((Modifier::Control | Modifier::Shift, 63)));
        assert_eq!(parse("mod+space"), Ok((Modifier::Control, 57)));
        assert_eq!(parse("XF86AudioMute"), Ok((Modifier::empty(), 113)));
        assert_eq!(parse("alt+9"), Ok((Modifier::Alt, 10)));
    }

    #[test]
    fn super_alone_is_key_zero() {
        assert_eq!(parse("super"), Ok((Modifier::Super, 0)));
        assert_eq!(parse("Meta"), Ok((Modifier::Super, 0)));
    }

    #[test]
    fn what_cannot_be_bound_is_named() {
        assert!(parse("").is_err());
        assert!(parse("super+").is_err());
        assert!(parse("hyper+h").unwrap_err().contains("unknown modifier hyper"));
        assert!(parse("super+f13").unwrap_err().contains("unknown key f13"));
    }
}
