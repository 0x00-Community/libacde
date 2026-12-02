use std::num::NonZeroUsize;

use async_io::block_on;
use futures_lite::StreamExt;
use serde::{Serialize, de::DeserializeOwned};
use zbus::names::{BusName, InterfaceName, MemberName};
use zbus::proxy::{CacheProperties, MethodFlags};
use zbus::wire::DynamicDeserialize;
use zbus::{Connection, DynamicType, Error, MatchRule, Message, MessageStream, ObjectPath, Result, Type, fdo};

pub struct Proxy<'a>(zbus::Proxy<'a>);

impl<'a> Proxy<'a> {
    pub fn new<D, P, I>(connection: &Connection, destination: D, path: P, interface: I) -> Result<Self>
    where
        D: TryInto<BusName<'a>>,
        P: TryInto<ObjectPath<'a>>,
        I: TryInto<InterfaceName<'a>>,
        D::Error: Into<Error>,
        P::Error: Into<Error>,
        I::Error: Into<Error>,
    {
        block_on(zbus::Proxy::new(connection, destination, path, interface)).map(Self)
    }

    pub fn uncached(connection: &Connection, destination: &'a str, path: impl TryInto<ObjectPath<'a>, Error: Into<Error>>, interface: &'a str) -> Result<Self> {
        block_on(zbus::proxy::Builder::new(connection).destination(destination).path(path).interface(interface).cache_properties(CacheProperties::No).build())
            .map(Self)
    }

    pub fn get_property<T: DeserializeOwned + Type>(&self, name: &str) -> Result<T> {
        block_on(self.0.get_property(name))
    }

    pub fn set_property<T: Serialize + Type>(&self, name: &str, value: T) -> fdo::Result<()> {
        block_on(self.0.set_property(name, value))
    }

    pub fn call<'m, M, B, R>(&self, method: M, body: &B) -> Result<R>
    where
        M: TryInto<MemberName<'m>, Error: Into<Error>>,
        B: Serialize + DynamicType,
        R: for<'d> DynamicDeserialize<'d>,
    {
        block_on(self.0.call(method, body))
    }

    pub fn call_with_flags<B, R>(&self, method: &str, flags: MethodFlags, body: &B) -> Result<Option<R>>
    where
        B: Serialize + DynamicType,
        R: for<'d> DynamicDeserialize<'d>,
    {
        block_on(self.0.call_with_flags(method, flags, body))
    }
}

pub struct MessageIterator(MessageStream);

impl MessageIterator {
    pub fn for_match_rule(rule: MatchRule<'_>, connection: &Connection, capacity: Option<NonZeroUsize>) -> Result<Self> {
        block_on(MessageStream::for_match_rule(rule, connection, capacity)).map(Self)
    }
}

impl Iterator for MessageIterator {
    type Item = Result<Message>;

    fn next(&mut self) -> Option<Self::Item> {
        block_on(self.0.next())
    }
}
