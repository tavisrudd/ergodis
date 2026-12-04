//! Shared fixed-width clause records and implication.
use super::ClauseRecord;
#[cfg(test)]
use ergodis_sat::plan::append_fixed;
#[cfg(test)]
use ergodis_sat::plan::append_literals;

impl ClauseRecord {
    #[inline(always)]
    pub(super) fn from_literals<const WIDTH: usize>(clause: &[i32; WIDTH], ordinal: u32) -> Self {
        const { assert!(WIDTH <= 8) };
        let mut support = [0; 8];
        let mut mask = 0;
        for (i, &literal) in clause.iter().enumerate() {
            support[i] = literal.unsigned_abs() as u16;
            mask |= u8::from(literal < 0) << i;
        }
        Self {
            support,
            ordinal,
            width: WIDTH as u8,
            mask,
            _pad: Default::default(),
        }
    }
}

macro_rules! with_clause_width {
    ($input:expr, [$($width:literal),+], $chunk:ident, $body:expr) => {{
        let input = $input;
        match input.len() {
            $($width => {
                let $chunk = input.first_chunk::<$width>().unwrap();
                $body
            },)+
            _ => unreachable!("clause exceeds recognition width"),
        }
    }};
}

macro_rules! clause_record {
    ($clause:expr, $ordinal:expr) => {
        with_clause_width!(
            $clause,
            [0, 1, 2, 3, 4, 5, 6, 7, 8],
            chunk,
            ClauseRecord::from_literals(chunk, $ordinal)
        )
    };
}

macro_rules! record_implies {
    ($record:expr, $clause:expr) => {{
        let record = $record;
        let clause = $clause;
        (0..usize::from(record.width)).all(|j| {
            let literal = record.literal(j);
            clause
                .binary_search_by_key(&literal.unsigned_abs(), |v| v.unsigned_abs())
                .is_ok_and(|i| clause[i] == literal)
        })
    }};
}

#[cfg(test)]
mod tests;
