use std::cell::RefCell;


pub fn busy_stamp() -> u64 {
    crate::log::start().elapsed().as_millis() as u64 + 1
}

thread_local! {
    static PAGE_NAME: RefCell<Option<String>> = const { RefCell::new(None) };
}

pub fn name_page(name: Option<String>) {
    PAGE_NAME.with(|n| *n.borrow_mut() = name);
}

pub fn web_name() -> String {
    PAGE_NAME.with(|n| n.borrow().clone()).unwrap_or_else(|| "broker".to_owned())
}
