#[cfg(feature = "engine-v8")]
mod v8;
#[cfg(feature = "engine-v8")]
pub use self::v8::*;

pub trait Loader {
    fn resolve(&self, specifier: &str, referrer: &str) -> Result<String, String>;
    fn load(&self, url: &str) -> Result<String, String>;
}
