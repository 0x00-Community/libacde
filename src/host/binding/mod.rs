mod args;
mod buffer;
mod error;
mod input;
mod later;
pub(crate) mod v8;
mod value;

pub(crate) use args::Args;
pub(crate) use buffer::{Buffer, Element, Store, View};
pub(crate) use error::{Error, ErrorKind};
pub(crate) use input::{DEPTH, Input};
#[cfg(feature = "engine-j8")]
pub(crate) use later::After;
#[allow(unused_imports)]
pub(crate) use later::Settle;
#[cfg(feature = "engine-j8")]
pub(crate) use later::Slot;
pub(crate) use later::{Callback, Delivery, Done, Executor, Hold, Later, Post, Runner};
pub(crate) use value::{Floats, Id, Ids, Value};

pub(crate) type Native = fn(&mut dyn Args) -> Result<Value, Error>;

pub(crate) type Table = [(&'static str, Native)];

pub(crate) type Values = Vec<(&'static str, Value)>;

macro_rules! natives {
    ($vis:vis $table:ident: $($name:literal => fn $f:ident($args:ident) $body:block)*) => {
        $(
            #[allow(unused_variables)]
            fn $f($args: &mut dyn $crate::host::binding::Args) -> Result<$crate::host::binding::Value, $crate::host::binding::Error> $body
        )*

        $vis static $table: &$crate::host::binding::Table = &[$(($name, $f)),*];
    };
}

pub(crate) use natives;
