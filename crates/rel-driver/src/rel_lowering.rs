//! Typed readout for normalized Rel programs.
//!
//! The executed backend assembles a prepared Datalog source per layer in
//! `rel_stratified`. A cold wire representation of that same source is exported
//! by `rel_wire_export` from the captured prepared bytes.

use ergodis_rel_frontend::lower::{
    LowerFailure, Rir, RELATION_WITNESS, REL_AUXILIARY, REL_INPUT, VALUE_BOOL, VALUE_ENTITY,
    VALUE_INT, VALUE_TEXT,
};
use ergodis_rel_frontend::ErrorCode;

/// How one relation of the lowered program reads back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelationReadout {
    /// The mangled identifier in the contract program.
    pub name: String,
    /// The flattened source spelling, module chain included.
    pub source: String,
    pub arity: u8,
    /// True for a relation binarization introduced; filtered from readout but
    /// present in the certificate, because it is part of what was proved.
    pub auxiliary: bool,
    pub input: bool,
    pub stratum: u16,
    /// Column types, as the relational IR recorded them.
    pub columns: Vec<u8>,
}

/// One entry of the value dictionary, decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValueReadout {
    pub id: u32,
    pub kind: u8,
    /// The typed literal's text: the decimal integer, `true`/`false`, or the
    /// source spelling of a string or entity reference.
    pub text: String,
}

/// The map from a lowered program's tuples back to typed source values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Readout {
    pub relations: Vec<RelationReadout>,
    pub values: Vec<ValueReadout>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("unknown value ID {value} at tuple column {column}")]
pub struct DecodeError {
    pub column: usize,
    pub value: u32,
}

impl Readout {
    /// Decodes one tuple of one relation into its typed values.
    pub fn decode(&self, tuple: &[u32]) -> Result<Vec<&str>, DecodeError> {
        tuple
            .iter()
            .enumerate()
            .map(|(column, &value)| {
                self.values
                    .get(value as usize)
                    .filter(|entry| entry.id == value)
                    .map(|entry| entry.text.as_str())
                    .ok_or(DecodeError { column, value })
            })
            .collect()
    }

    /// The relations a consumer reads out: everything the source named, with
    /// the auxiliaries binarization introduced filtered away.
    pub fn visible(&self) -> impl Iterator<Item = &RelationReadout> {
        self.relations.iter().filter(|r| !r.auxiliary)
    }
}

pub(crate) fn outside(start: u32, end: u32, related: u32) -> LowerFailure {
    LowerFailure::at(ErrorCode::OutsideFragment, start, end, related)
}

fn name_of(rir: &Rir, relation: u32) -> String {
    String::from_utf8_lossy(rir.name(relation)).into_owned()
}

/// The readout map of a normalized relational IR: every relation's mangled
/// backend name, flattened source spelling, column types and stratum, and the
/// decoded value dictionary.
///
/// It is a property of the lowered program alone, so the single-program
/// projection and the stratified one share it and a consumer reads one closure
/// however many contract programs established it.
pub fn readout_of(rir: &Rir, source: &[u8]) -> Readout {
    let mut readout = Vec::with_capacity(rir.relations().len());
    for (id, record) in rir.relations().iter().enumerate() {
        let name = name_of(rir, id as u32);
        let mut spelling = String::new();
        for (position, part) in rir.parts(id as u32).iter().enumerate() {
            if position > 0 {
                spelling.push(':');
            }
            spelling.push_str(&String::from_utf8_lossy(
                &source[part.start as usize..part.end as usize],
            ));
        }
        let auxiliary = record.kind == REL_AUXILIARY || record.flags & RELATION_WITNESS != 0;
        if auxiliary {
            spelling.clone_from(&name);
        }
        readout.push(RelationReadout {
            name,
            source: spelling,
            arity: record.arity,
            auxiliary,
            input: record.kind == REL_INPUT,
            stratum: record.stratum,
            columns: rir.column_types(id as u32).to_vec(),
        });
    }
    Readout {
        relations: readout,
        values: values_of(rir, source),
    }
}

fn values_of(rir: &Rir, source: &[u8]) -> Vec<ValueReadout> {
    rir.values()
        .iter()
        .map(|value| ValueReadout {
            id: value.id,
            kind: value.kind,
            text: match value.kind {
                VALUE_INT => value.int.to_string(),
                VALUE_BOOL => (value.int != 0).to_string(),
                VALUE_TEXT | VALUE_ENTITY => {
                    String::from_utf8_lossy(&source[value.start as usize..value.end as usize])
                        .into_owned()
                }
                _ => String::new(),
            },
        })
        .collect()
}

#[cfg(test)]
mod tests;
