use std::sync::LazyLock;

use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MessageBoxLimits {
    pub buttons: [usize; 2],
    pub button_label: [usize; 2],
    pub checkboxes: [usize; 2],
    pub checkbox_label: [usize; 2],
    pub text_bytes: usize,
}

pub static MESSAGE_BOX: LazyLock<MessageBoxLimits> = LazyLock::new(|| limits(include_str!("../message-box.json")));

fn limits(text: &str) -> MessageBoxLimits {
    let given: Value = serde_json::from_str(text).expect("message-box.json is JSON");
    let number = |value: &Value| value.as_u64().and_then(|n| usize::try_from(n).ok()).expect("message-box.json holds whole numbers");
    let range = |key: &str| {
        let pair = given[key].as_array().filter(|pair| pair.len() == 2).unwrap_or_else(|| panic!("message-box.json: {key} is [min, max]"));
        [number(&pair[0]), number(&pair[1])]
    };
    MessageBoxLimits {
        buttons: range("buttons"),
        button_label: range("buttonLabel"),
        checkboxes: range("checkboxes"),
        checkbox_label: range("checkboxLabel"),
        text_bytes: number(&given["textBytes"]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_limits_come_from_the_contract_file() {
        assert_eq!(MESSAGE_BOX.buttons, [1, 8]);
        assert_eq!(MESSAGE_BOX.button_label, [1, 128]);
        assert_eq!(MESSAGE_BOX.checkboxes, [0, 4]);
        assert_eq!(MESSAGE_BOX.checkbox_label, [1, 256]);
        assert_eq!(MESSAGE_BOX.text_bytes, 64 * 1024);
    }
}
