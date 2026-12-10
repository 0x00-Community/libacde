use std::sync::LazyLock;

use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MessageBoxLimits {
    pub buttons: [usize; 2],
    pub button_label: [usize; 2],
    pub checkboxes: [usize; 2],
    pub checkbox_label: [usize; 2],
    pub text_bytes: usize,
}

pub static MESSAGE_BOX: LazyLock<MessageBoxLimits> =
    LazyLock::new(|| serde_json::from_str(include_str!("../acde-api/message-box.json")).expect("acde-api/message-box.json holds the message box limits"));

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
