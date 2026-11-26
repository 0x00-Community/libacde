use std::collections::HashMap;
use std::ops::{Deref, DerefMut};

mod args;
mod buffer;
mod error;
mod input;
mod later;
#[cfg(feature = "engine-v8")]
pub(crate) mod v8;
mod value;

pub use args::Args;
pub use buffer::{Buffer, Element, Store, View};
pub use error::{Error, ErrorKind};
pub use input::{DEPTH, Input};
#[cfg(feature = "engine-j8")]
pub use later::After;
#[allow(unused_imports)]
pub use later::Settle;
#[cfg(feature = "engine-j8")]
pub use later::Slot;
pub use later::{Callback, Delivery, Done, Executor, Hold, Later, Post, Runner};
pub use value::{Floats, Id, Ids, Value};

pub struct Slab<T> {
    next: u32,
    items: HashMap<u32, T>,
}

impl<T> Default for Slab<T> {
    fn default() -> Self {
        Self { next: 0, items: HashMap::new() }
    }
}

impl<T> Slab<T> {
    pub fn next_id(&mut self) -> u32 {
        self.next = self.next.wrapping_add(1).max(1);
        self.next
    }

    pub fn add(&mut self, item: T) -> u32 {
        let id = self.next_id();
        self.items.insert(id, item);
        id
    }
}

impl<T> Deref for Slab<T> {
    type Target = HashMap<u32, T>;
    fn deref(&self) -> &Self::Target {
        &self.items
    }
}

impl<T> DerefMut for Slab<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.items
    }
}

pub type Native = fn(&mut dyn Args) -> Result<Value, Error>;

pub type Table = [(&'static str, Native)];

pub type Values = Vec<(&'static str, Value)>;

#[macro_export]
macro_rules! natives {
    ($vis:vis $table:ident: $($(#[$attr:meta])* $name:literal => fn $f:ident($args:ident) $body:block)*) => {
        $(
            $(#[$attr])*
            #[allow(unused_variables)]
            fn $f($args: &mut dyn $crate::binding::Args) -> Result<$crate::binding::Value, $crate::binding::Error> $body
        )*

        $vis static $table: &$crate::binding::Table = &[$($(#[$attr])* ($name, $f)),*];
    };
}

pub use crate::natives;
