//! Reading the facts of a rule document. Facts past the limit are counted and
//! not kept, so a document that is refused for them takes little memory.

use super::limits::MAX_FACTS;
use serde::de::{Deserialize, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use std::fmt;
use std::marker::PhantomData;

/// The facts of each relation in the order of the document, repeated names
/// included.
pub(super) struct Given<F> {
    /// The first `MAX_FACTS` facts.
    pub relations: Vec<(String, Vec<F>)>,
    /// How many facts the document has.
    pub count: u64,
}

impl<'de, F: Deserialize<'de>> Deserialize<'de> for Given<F> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(Relations(PhantomData))
    }
}

struct Relations<F>(PhantomData<F>);

impl<'de, F: Deserialize<'de>> Visitor<'de> for Relations<F> {
    type Value = Given<F>;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("an object")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Given<F>, A::Error> {
        let mut given = Given {
            relations: Vec::new(),
            count: 0,
        };
        while let Some(name) = map.next_key()? {
            let rows = map.next_value_seed(Rows(&mut given.count, PhantomData))?;
            given.relations.push((name, rows));
        }
        Ok(given)
    }
}

/// Reads one relation's facts, given the count of those before it.
struct Rows<'a, F>(&'a mut u64, PhantomData<F>);

impl<'de, F: Deserialize<'de>> DeserializeSeed<'de> for Rows<'_, F> {
    type Value = Vec<F>;
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Vec<F>, D::Error> {
        deserializer.deserialize_seq(self)
    }
}

impl<'de, F: Deserialize<'de>> Visitor<'de> for Rows<'_, F> {
    type Value = Vec<F>;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a list")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Vec<F>, A::Error> {
        let mut rows = Vec::new();
        while let Some(row) = list.next_element()? {
            if *self.0 < MAX_FACTS {
                rows.push(row);
            }
            *self.0 += 1;
        }
        Ok(rows)
    }
}
