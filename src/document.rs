//! Reading the JSON documents of the solvers, and what their reports share.

pub(crate) mod mistakes;
mod syntax;

use ergodis_report::{Diagnostic, Kind, LimitValue, Report};
use serde::de::value::MapAccessDeserializer;
use serde::de::{Deserializer, MapAccess, Visitor};
use serde::Deserialize;
use std::result::Result as StdResult;

/// A struct read only from a JSON object. A derived reader also takes a list
/// of the field values, which would accept `[3, 5]` for an option.
pub(crate) struct Object<T>(pub T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> StdResult<Self, D::Error> {
        struct Fields<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for Fields<T> {
            type Value = T;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> StdResult<T, A::Error> {
                T::deserialize(MapAccessDeserializer::new(map))
            }
        }
        let fields = Fields(std::marker::PhantomData);
        deserializer.deserialize_map(fields).map(Object)
    }
}

/// Read `document`, or find every mistake in it.
pub(crate) fn read<T: for<'de> Deserialize<'de>>(
    document: &[u8],
    walk: fn(&mut mistakes::Reader, &serde_json::value::RawValue),
) -> StdResult<T, Report> {
    serde_json::from_slice::<Object<T>>(document)
        .map(|object| object.0)
        .map_err(|error| mistakes::find(document, walk, &error.to_string()))
}

pub(crate) fn over(code: &'static str, message: impl Into<String>) -> Diagnostic {
    Diagnostic::new(Kind::Limit, code, message)
}

pub(crate) fn limit(diagnostic: Diagnostic, value: u64) -> Report {
    Report::limit(diagnostic, Some(LimitValue::Count(value)))
}
