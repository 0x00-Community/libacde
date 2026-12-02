#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MessageBoxRequest {
    pub kind: String,
    pub title: String,
    pub message: String,
    pub detail: String,
    pub buttons: Vec<String>,
    pub default_id: usize,
    pub cancel_id: usize,
    pub checkbox_label: String,
    pub checkbox_checked: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MessageBoxAnswer {
    pub response: usize,
    pub checkbox_checked: bool,
}
