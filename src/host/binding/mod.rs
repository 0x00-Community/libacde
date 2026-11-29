mod args;
mod buffer;
mod error;
mod input;
mod later;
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
