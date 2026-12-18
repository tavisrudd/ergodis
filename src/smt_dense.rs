//! Source-bound dense certificates of SMT-LIB `check-sat` answers: a model,
//! or a CDCL(T) refutation as counted tables. Decoding grants no checking
//! authority; the existing verifier checks a decoded certificate against the
//! check's retained verification condition.

use crate::dense_fields::{count, json32};
use ergodis_certificate_codec::{
    DecodeLimits, DecoderRegistration, DensePayload, DenseReader, Error, Header, JsonWriter,
    PayloadReader, PayloadWriter, Result,
};
use ergodis_ufidl::contract::{
    Atom, CheckResult, CheckStats, CongruenceStep, FarkasTerm, ModelCertificate, SplitKind,
    TheoryLemma, UnsatProof,
};
use ergodis_ufidl::rat::{ExactRat, RatParts};
use ergodis_ufidl::SmtAnswer;
use num_bigint::{BigInt, BigUint, Sign};
use num_integer::Integer;
use num_traits::One;
use std::io::Write;

pub const FORMAT: &str = "smt-check.le.v1";
const BODY_NONE: u32 = 0;
const BODY_MODEL: u32 = 1;
const BODY_DIRECT_FALSE: u32 = 2;
const BODY_CDCL: u32 = 3;

/// An SMT-LIB script's digest, hashed once with input reading.
pub struct SmtScriptSource([u8; 32]);
impl SmtScriptSource {
    pub fn new(script: &[u8]) -> Self {
        Self(*blake3::hash(script).as_bytes())
    }
    /// The source identity of the script's `check-sat` number `index`, from zero.
    pub fn check_identity(&self, index: u64) -> [u8; 32] {
        let mut hash = blake3::Hasher::new();
        hash.update(b"smt-check-source-v1");
        hash.update(&self.0);
        hash.update(&index.to_le_bytes());
        *hash.finalize().as_bytes()
    }
}

#[derive(Clone, Copy)]
enum Body<'a> {
    None,
    Model(&'a [i64]),
    DirectFalse,
    Cdcl(&'a [TheoryLemma], &'a [SplitKind], &'a [Vec<u32>], Counts),
    /// A proof shape the CDCL(T) search does not produce; encoding refuses.
    Unsupported,
}

/// Table and pool lengths of a refutation, in payload order.
#[derive(Clone, Copy)]
struct Counts([usize; 9]);
const LEMMAS: usize = 0;
const ATOMS: usize = 1;
const STEPS: usize = 2;
const ROWS: usize = 3;
const SPLITS: usize = 4;
const CLAUSES: usize = 5;
const ENTRIES: usize = 6;
const LIMBS: usize = 7;
const LITERALS: usize = 8;
/// Bytes per record of each table and pool.
const WIDTHS: [u64; 9] = [12, 24, 8, 32, 24, 4, 12, 8, 4];

impl Counts {
    fn of(lemmas: &[TheoryLemma], splits: &[SplitKind], clauses: &[Vec<u32>]) -> Option<Self> {
        let mut c = [0; 9];
        (c[LEMMAS], c[SPLITS], c[CLAUSES]) = (lemmas.len(), splits.len(), clauses.len());
        for lemma in lemmas {
            let UnsatProof::Farkas { congruences, terms } = &lemma.proof else {
                return None;
            };
            c[ATOMS] += lemma.premises.len();
            c[ENTRIES] += lemma
                .premises
                .iter()
                .map(|a| linear(a).len())
                .sum::<usize>();
            c[STEPS] += congruences.len();
            c[ROWS] += terms.len();
            for row in terms {
                c[ENTRIES] += row.terms.len();
                c[LIMBS] += multiplier(&row.multiplier).3;
            }
        }
        for split in splits {
            split_item(split)?;
            if let SplitKind::LinearBranch { terms, .. } = split {
                c[ENTRIES] += terms.len();
            }
        }
        c[LITERALS] = clauses.iter().map(Vec::len).sum();
        Some(Self(c))
    }
}

/// One premise atom or split: kind, two terms, entry count and bound.
type Item = (u32, u32, u32, u32, i64);
#[inline(always)]
fn atom(a: &Atom) -> Item {
    match a {
        Atom::DiffLe { lhs, rhs, bound } => (0, *lhs, *rhs, 0, *bound),
        Atom::LinearLe { terms, bound } => (1, 0, 0, terms.len() as u32, *bound),
        Atom::Eq { lhs, rhs } => (2, *lhs, *rhs, 0, 0),
        Atom::Neq { lhs, rhs } => (3, *lhs, *rhs, 0, 0),
    }
}
#[inline(always)]
fn linear(a: &Atom) -> &[(u32, i64)] {
    match a {
        Atom::LinearLe { terms, .. } => terms,
        _ => &[],
    }
}
#[inline(always)]
fn split_item(s: &SplitKind) -> Option<Item> {
    Some(match s {
        SplitKind::IntegerBranch { term, floor } => (0, *term, 0, 0, *floor),
        SplitKind::LinearBranch { terms, floor } => (1, 0, 0, terms.len() as u32, *floor),
        SplitKind::Trichotomy { lhs, rhs } => (2, *lhs, *rhs, 0, 0),
        SplitKind::Disequality { lhs, rhs } => (3, *lhs, *rhs, 0, 0),
        SplitKind::Disjunction { .. } => return None,
    })
}
/// A multiplier's row fields: numerator, or its limb count; denominator, or
/// its limb count; form (0 small, 1 big positive, 2 big negative); limbs.
#[inline(always)]
fn multiplier(m: &ExactRat) -> (i64, u64, u32, usize) {
    match m.parts() {
        RatParts::Small(num, den) => (num, den, 0, 0),
        RatParts::Big(num, den) => {
            let (n, d) = (num.iter_u64_digits().len(), den.iter_u64_digits().len());
            let form = if num.sign() == Sign::Minus { 2 } else { 1 };
            (n as i64, d as u64, form, n + d)
        }
    }
}
#[inline(always)]
fn farkas(lemma: &TheoryLemma) -> (&[CongruenceStep], &[FarkasTerm]) {
    match &lemma.proof {
        UnsatProof::Farkas { congruences, terms } => (congruences, terms),
        _ => (&[], &[]),
    }
}

/// Borrow one `check-sat` record. Construction counts the refutation tables
/// without allocating; no solving, checking or JSON occurs while writing.
pub struct SmtCheckPayload<'a> {
    identity: [u8; 32],
    index: u64,
    answer: u32,
    stats: CheckStats,
    body: Body<'a>,
}
impl<'a> SmtCheckPayload<'a> {
    /// The record of check `index` with its printed answer, `None` for a
    /// refused check, and the solver's result when it answered: the
    /// `index`, `answer` and `result` of an `SmtCheck`.
    pub fn new(
        source: &SmtScriptSource,
        index: u64,
        answer: Option<SmtAnswer>,
        result: Option<&'a CheckResult>,
    ) -> Self {
        let body = match (answer, result) {
            (Some(SmtAnswer::Unknown) | None, _) => Body::None,
            // The model record holds 64-bit values only.
            (Some(SmtAnswer::Sat), Some(CheckResult::Invalid { model, .. }))
                if model.wide.is_empty() =>
            {
                Body::Model(&model.values)
            }
            (Some(SmtAnswer::Unsat), Some(CheckResult::Valid { proof, .. })) => match proof {
                UnsatProof::DirectFalse => Body::DirectFalse,
                UnsatProof::CdclTheory {
                    lemmas,
                    splits,
                    rup_clauses,
                } => Counts::of(lemmas, splits, rup_clauses).map_or(Body::Unsupported, |c| {
                    Body::Cdcl(lemmas, splits, rup_clauses, c)
                }),
                _ => Body::Unsupported,
            },
            _ => Body::Unsupported,
        };
        Self {
            identity: source.check_identity(index),
            index,
            answer: match answer {
                Some(SmtAnswer::Unknown) => 0,
                Some(SmtAnswer::Sat) => 1,
                Some(SmtAnswer::Unsat) => 2,
                None => 3,
            },
            stats: result.map(CheckResult::stats).unwrap_or_default(),
            body,
        }
    }
}

/// Bytes staged on the stack between calls to the common writer.
const STAGE: usize = 4096;

/// Records staged on the stack and passed to the common writer a stage at a
/// time. The encoding runs inside the output clock, so its per-record path
/// is forced inline and calls out only once per stage.
struct Staged<'w, 'a, W: Write + ?Sized> {
    w: &'w mut PayloadWriter<'a, W>,
    len: usize,
    stage: [u8; STAGE],
}
impl<W: Write + ?Sized> Staged<'_, '_, W> {
    #[inline(always)]
    fn put<const N: usize>(&mut self, record: [u8; N]) -> Result<()> {
        // `at + N <= STAGE` on both arms, so the slice below needs no check.
        let at = if self.len > STAGE - N {
            self.flush()?;
            0
        } else {
            self.len
        };
        self.stage[at..at + N].copy_from_slice(&record);
        self.len = at + N;
        Ok(())
    }
    fn flush(&mut self) -> Result<()> {
        // `len <= STAGE` always; `min` states it without a panic path.
        let len = std::mem::take(&mut self.len).min(STAGE);
        self.w.bytes(&self.stage[..len])
    }
    #[inline(always)]
    fn u32(&mut self, value: u32) -> Result<()> {
        self.put(value.to_le_bytes())
    }
    #[inline(always)]
    fn u64(&mut self, value: u64) -> Result<()> {
        self.put(value.to_le_bytes())
    }
}
#[inline(always)]
fn write_item<W: Write + ?Sized>(w: &mut Staged<'_, '_, W>, item: Item) -> Result<()> {
    let (kind, a, b, n, value) = item;
    let mut r = [0; 24];
    r[0..4].copy_from_slice(&kind.to_le_bytes());
    r[4..8].copy_from_slice(&a.to_le_bytes());
    r[8..12].copy_from_slice(&b.to_le_bytes());
    r[12..16].copy_from_slice(&n.to_le_bytes());
    r[16..24].copy_from_slice(&value.to_le_bytes());
    w.put(r)
}
#[inline(always)]
fn write_entries<W: Write + ?Sized>(w: &mut Staged<'_, '_, W>, e: &[(u32, i64)]) -> Result<()> {
    for &(term, coeff) in e {
        let mut r = [0; 12];
        r[0..4].copy_from_slice(&term.to_le_bytes());
        r[4..12].copy_from_slice(&coeff.to_le_bytes());
        w.put(r)?;
    }
    Ok(())
}
#[inline(always)]
fn write_row<W: Write + ?Sized>(w: &mut Staged<'_, '_, W>, row: &FarkasTerm) -> Result<()> {
    let (num, den, form, _) = multiplier(&row.multiplier);
    let mut r = [0; 32];
    r[0..8].copy_from_slice(&row.bound.to_le_bytes());
    r[8..16].copy_from_slice(&num.to_le_bytes());
    r[16..24].copy_from_slice(&den.to_le_bytes());
    r[24..28].copy_from_slice(&(row.terms.len() as u32).to_le_bytes());
    r[28..32].copy_from_slice(&form.to_le_bytes());
    w.put(r)
}
/// The refutation's counts, tables and pools in the order of the spec, by
/// nested loops over the lemma table.
fn write_cdcl<W: Write + ?Sized>(
    w: &mut Staged<'_, '_, W>,
    lemmas: &[TheoryLemma],
    splits: &[SplitKind],
    clauses: &[Vec<u32>],
    c: Counts,
) -> Result<()> {
    for n in c.0 {
        w.u32(n as u32)?;
    }
    w.u32(0)?;
    for l in lemmas {
        let (steps, rows) = farkas(l);
        let mut r = [0; 12];
        r[0..4].copy_from_slice(&(l.premises.len() as u32).to_le_bytes());
        r[4..8].copy_from_slice(&(steps.len() as u32).to_le_bytes());
        r[8..12].copy_from_slice(&(rows.len() as u32).to_le_bytes());
        w.put(r)?;
    }
    for l in lemmas {
        for a in &l.premises {
            write_item(w, atom(a))?;
        }
    }
    for l in lemmas {
        for s in farkas(l).0 {
            let mut r = [0; 8];
            r[0..4].copy_from_slice(&s.lhs.to_le_bytes());
            r[4..8].copy_from_slice(&s.rhs.to_le_bytes());
            w.put(r)?;
        }
    }
    for l in lemmas {
        for row in farkas(l).1 {
            write_row(w, row)?;
        }
    }
    // Counting refused every split without an item.
    for s in splits {
        if let Some(item) = split_item(s) {
            write_item(w, item)?;
        }
    }
    for clause in clauses {
        w.u32(clause.len() as u32)?;
    }
    for l in lemmas {
        for a in &l.premises {
            write_entries(w, linear(a))?;
        }
    }
    for l in lemmas {
        for row in farkas(l).1 {
            write_entries(w, &row.terms)?;
        }
    }
    for s in splits {
        if let SplitKind::LinearBranch { terms, .. } = s {
            write_entries(w, terms)?;
        }
    }
    for l in lemmas {
        for row in farkas(l).1 {
            if let RatParts::Big(num, den) = row.multiplier.parts() {
                for limb in num.iter_u64_digits().chain(den.iter_u64_digits()) {
                    w.u64(limb)?;
                }
            }
        }
    }
    for clause in clauses {
        for &literal in clause {
            w.u32(literal)?;
        }
    }
    Ok(())
}

impl DensePayload for SmtCheckPayload<'_> {
    fn format_id(&self) -> &str {
        FORMAT
    }
    fn source_identity(&self) -> [u8; 32] {
        self.identity
    }
    fn encoded_len(&self) -> Result<u64> {
        let max = u32::MAX as usize;
        Ok(match self.body {
            Body::None | Body::DirectFalse => 40,
            Body::Model(values) => 48 + 8 * u64::from(count(values.len(), max)?),
            Body::Cdcl(.., c) => {
                let mut bytes = 80;
                for (n, width) in c.0.into_iter().zip(WIDTHS) {
                    bytes += u64::from(count(n, max)?) * width;
                }
                bytes
            }
            Body::Unsupported => {
                return Err(Error::Refused("SMT certificate without a dense form"))
            }
        })
    }
    fn encode_body<W: Write + ?Sized>(&self, w: &mut PayloadWriter<'_, W>) -> Result<()> {
        let s = self.stats;
        let kind = match self.body {
            Body::None | Body::Unsupported => BODY_NONE,
            Body::Model(_) => BODY_MODEL,
            Body::DirectFalse => BODY_DIRECT_FALSE,
            Body::Cdcl(..) => BODY_CDCL,
        };
        let w = &mut Staged {
            w,
            len: 0,
            stage: [0; STAGE],
        };
        let stats = [
            s.branches_explored,
            s.idl_runs,
            s.simplex_pivots,
            s.congruence_steps,
        ];
        for word in [1, self.answer, kind, 0] {
            w.u32(word)?;
        }
        w.u64(self.index)?;
        for word in stats {
            w.u32(word)?;
        }
        match self.body {
            Body::Model(values) => {
                w.u32(values.len() as u32)?;
                w.u32(0)?;
                for &value in values {
                    w.u64(value as u64)?;
                }
            }
            Body::Cdcl(lemmas, splits, clauses, c) => write_cdcl(w, lemmas, splits, clauses, c)?,
            _ => {}
        }
        w.flush()
    }
}

/// A decoded `check-sat` record: the answer (`None` for a refused check),
/// the solver's counters, and the model or refutation of a `sat` or `unsat`
/// answer, in the form the verifier takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmtDenseCheck {
    pub index: u64,
    pub answer: Option<SmtAnswer>,
    pub stats: CheckStats,
    pub certificate: Option<CheckResult>,
}

/// Decode one artifact. Pass the identity the consumer expects, from
/// [`SmtScriptSource::check_identity`], to bind it to the retained script.
pub fn decode(
    bytes: &[u8],
    limits: DecodeLimits,
    expected: Option<&[u8; 32]>,
) -> Result<SmtDenseCheck> {
    DenseReader::new(bytes).decode_payload(FORMAT, limits, expected, |_, _, r| {
        read(r).map(|(check, _)| check)
    })
}

fn bad(what: &'static str) -> Error {
    Error::NonCanonical(what)
}
/// The decoded record, with a refutation's counts in table order.
fn read(r: &mut PayloadReader<'_>) -> Result<(SmtDenseCheck, Option<[u32; 9]>)> {
    let (version, answer, kind, reserved) = (r.u32()?, r.u32()?, r.u32()?, r.u32()?);
    let index = r.u64()?;
    let stats = CheckStats {
        branches_explored: r.u32()?,
        idl_runs: r.u32()?,
        simplex_pivots: r.u32()?,
        congruence_steps: r.u32()?,
    };
    let (answer, kinds): (_, &[u32]) = match answer {
        0 => (Some(SmtAnswer::Unknown), &[BODY_NONE]),
        1 => (Some(SmtAnswer::Sat), &[BODY_MODEL]),
        2 => (Some(SmtAnswer::Unsat), &[BODY_DIRECT_FALSE, BODY_CDCL]),
        3 => (None, &[BODY_NONE]),
        _ => return Err(bad("SMT answer")),
    };
    if version != 1 || reserved != 0 || !kinds.contains(&kind) {
        return Err(bad("SMT check header"));
    }
    let mut counts = None;
    let certificate = match kind {
        BODY_MODEL => {
            let (n, zero) = (r.u32()?, r.u32()?);
            if zero != 0 {
                return Err(bad("SMT model header"));
            }
            r.claim_records(u64::from(n), 8)?;
            let values = (0..n).map(|_| r.i64()).collect::<Result<_>>()?;
            Some(CheckResult::Invalid {
                model: ModelCertificate::narrow(values),
                stats,
            })
        }
        BODY_DIRECT_FALSE => Some(CheckResult::Valid {
            proof: UnsatProof::DirectFalse,
            stats,
        }),
        BODY_CDCL => {
            let (proof, c) = read_cdcl(r)?;
            counts = Some(c);
            Some(CheckResult::Valid { proof, stats })
        }
        _ => None,
    };
    let check = SmtDenseCheck {
        index,
        answer,
        stats,
        certificate,
    };
    Ok((check, counts))
}

fn read_cdcl(r: &mut PayloadReader<'_>) -> Result<(UnsatProof, [u32; 9])> {
    let mut words = [0; 9];
    for n in &mut words {
        *n = r.u32()?;
    }
    let c = words.map(|n| n as usize);
    if r.u32()? != 0 {
        return Err(bad("SMT refutation counts"));
    }
    let claim =
        |r: &mut PayloadReader<'_>, table: usize| r.claim_records(c[table] as u64, WIDTHS[table]);
    claim(r, LEMMAS)?;
    let table = (0..c[LEMMAS])
        .map(|_| Ok([r.u32()? as usize, r.u32()? as usize, r.u32()? as usize]))
        .collect::<Result<Vec<_>>>()?;
    for (column, total) in [ATOMS, STEPS, ROWS].into_iter().enumerate() {
        if table.iter().map(|t| t[column] as u64).sum::<u64>() != c[total] as u64 {
            return Err(bad("SMT lemma table"));
        }
    }
    let n = claim(r, ATOMS)?;
    let atoms = read_items(r, n)?;
    claim(r, STEPS)?;
    let mut steps = (0..c[STEPS])
        .map(|_| {
            Ok(CongruenceStep {
                lhs: r.u32()?,
                rhs: r.u32()?,
            })
        })
        .collect::<Result<Vec<_>>>()?
        .into_iter();
    claim(r, ROWS)?;
    let rows = (0..c[ROWS])
        .map(|_| Ok((r.i64()?, r.i64()?, r.u64()?, r.u32()?, r.u32()?)))
        .collect::<Result<Vec<_>>>()?;
    let n = claim(r, SPLITS)?;
    let splits = read_items(r, n)?;
    claim(r, CLAUSES)?;
    let lengths = (0..c[CLAUSES])
        .map(|_| r.u32())
        .collect::<Result<Vec<_>>>()?;
    if lengths.iter().map(|&n| u64::from(n)).sum::<u64>() != c[LITERALS] as u64 {
        return Err(bad("SMT clause lengths"));
    }
    let mut left = claim(r, ENTRIES)?;
    let mut atoms = atoms
        .into_iter()
        .map(|i| read_atom(r, i, &mut left))
        .collect::<Result<Vec<_>>>()?
        .into_iter();
    let terms = rows
        .iter()
        .map(|row| read_entries(r, row.3, &mut left))
        .collect::<Result<Vec<_>>>()?;
    let splits = splits
        .into_iter()
        .map(|i| read_split(r, i, &mut left))
        .collect::<Result<Vec<_>>>()?;
    let mut limbs = claim(r, LIMBS)?;
    if left != 0 {
        return Err(bad("SMT entry pool"));
    }
    let mut rows = rows
        .iter()
        .zip(terms)
        .map(|(&(bound, num, den, _, form), terms)| {
            let multiplier = read_multiplier(r, (num, den, form), &mut limbs)?;
            Ok(FarkasTerm {
                terms,
                bound,
                multiplier,
            })
        })
        .collect::<Result<Vec<_>>>()?
        .into_iter();
    if limbs != 0 {
        return Err(bad("SMT limb pool"));
    }
    claim(r, LITERALS)?;
    let rup_clauses = lengths
        .iter()
        .map(|&n| (0..n).map(|_| r.u32()).collect())
        .collect::<Result<_>>()?;
    let lemmas = table
        .iter()
        .map(|&[a, s, f]| TheoryLemma {
            premises: atoms.by_ref().take(a).collect(),
            proof: UnsatProof::Farkas {
                congruences: steps.by_ref().take(s).collect(),
                terms: rows.by_ref().take(f).collect(),
            },
        })
        .collect();
    let proof = UnsatProof::CdclTheory {
        lemmas,
        splits,
        rup_clauses,
    };
    Ok((proof, words))
}

fn read_items(r: &mut PayloadReader<'_>, n: usize) -> Result<Vec<Item>> {
    (0..n)
        .map(|_| Ok((r.u32()?, r.u32()?, r.u32()?, r.u32()?, r.i64()?)))
        .collect()
}
/// Read `n` pool entries, counting them against the pool's declared length.
fn read_entries(r: &mut PayloadReader<'_>, n: u32, left: &mut usize) -> Result<Vec<(u32, i64)>> {
    *left = left.checked_sub(n as usize).ok_or(bad("SMT entry pool"))?;
    (0..n).map(|_| Ok((r.u32()?, r.i64()?))).collect()
}
fn read_atom(r: &mut PayloadReader<'_>, i: Item, left: &mut usize) -> Result<Atom> {
    Ok(match i {
        (0, lhs, rhs, 0, bound) => Atom::DiffLe { lhs, rhs, bound },
        (1, 0, 0, n, bound) => Atom::LinearLe {
            terms: read_entries(r, n, left)?,
            bound,
        },
        (2, lhs, rhs, 0, 0) => Atom::Eq { lhs, rhs },
        (3, lhs, rhs, 0, 0) => Atom::Neq { lhs, rhs },
        _ => return Err(bad("SMT premise atom")),
    })
}
fn read_split(r: &mut PayloadReader<'_>, i: Item, left: &mut usize) -> Result<SplitKind> {
    Ok(match i {
        (0, term, 0, 0, floor) => SplitKind::IntegerBranch { term, floor },
        (1, 0, 0, n, floor) => SplitKind::LinearBranch {
            terms: read_entries(r, n, left)?,
            floor,
        },
        (2, lhs, rhs, 0, 0) => SplitKind::Trichotomy { lhs, rhs },
        (3, lhs, rhs, 0, 0) => SplitKind::Disequality { lhs, rhs },
        _ => return Err(bad("SMT split")),
    })
}
/// A nonzero magnitude of `n` limbs, least significant first.
fn magnitude(r: &mut PayloadReader<'_>, n: u64, left: &mut usize) -> Result<BigUint> {
    let n = usize::try_from(n).map_err(|_| bad("SMT limb pool"))?;
    *left = left.checked_sub(n).ok_or(bad("SMT limb pool"))?;
    let mut bytes = Vec::with_capacity(8 * n);
    for _ in 0..n {
        bytes.extend_from_slice(&r.u64()?.to_le_bytes());
    }
    if n == 0 || bytes[bytes.len() - 8..] == [0; 8] {
        return Err(bad("SMT multiplier limbs"));
    }
    Ok(BigUint::from_bytes_le(&bytes))
}
/// The multiplier of a row, refusing any form but the canonical one
/// [`multiplier`] writes: lowest terms, positive denominator, and the big
/// form only for a value without a 64-bit numerator and denominator.
fn read_multiplier(
    r: &mut PayloadReader<'_>,
    (num, den, form): (i64, u64, u32),
    left: &mut usize,
) -> Result<ExactRat> {
    let value = match form {
        0 if den != 0 => ExactRat::from_ratio_i128(num.into(), den.into()),
        1 | 2 => {
            let sign = if form == 2 { Sign::Minus } else { Sign::Plus };
            let n = BigInt::from_biguint(sign, magnitude(r, num as u64, left)?);
            let d = BigInt::from(magnitude(r, den, left)?);
            if !n.gcd(&d).is_one() {
                return Err(bad("SMT multiplier not in lowest terms"));
            }
            ExactRat::from_big(n, d)
        }
        _ => return Err(bad("SMT multiplier form")),
    };
    let (n, d, f, _) = multiplier(&value);
    if (n, d, f) != (num, den, form) {
        return Err(bad("SMT multiplier not canonical"));
    }
    Ok(value)
}

fn decode_json(
    _: &Header,
    _: DecodeLimits,
    r: &mut PayloadReader<'_>,
    j: &mut JsonWriter<'_>,
) -> Result<()> {
    let (check, counts) = read(r)?;
    let s = check.stats;
    j.begin_object()?;
    j.field("index")?;
    j.u64(check.index)?;
    j.field("answer")?;
    j.string(check.answer.map_or("refused", SmtAnswer::as_str))?;
    j.field("stats")?;
    json32(
        j,
        &[
            s.branches_explored,
            s.idl_runs,
            s.simplex_pivots,
            s.congruence_steps,
        ],
    )?;
    j.field("model")?;
    match &check.certificate {
        Some(CheckResult::Invalid { model, .. }) => {
            j.begin_array()?;
            model.values.iter().try_for_each(|&v| j.i64(v))?;
            j.end_array()?;
        }
        _ => j.null()?,
    }
    // A refutation's table and pool counts in table order; the typed
    // decoder gives the refutation itself.
    j.field("refutation")?;
    match (&check.certificate, counts) {
        (_, Some(counts)) => json32(j, &counts)?,
        (Some(CheckResult::Valid { .. }), None) => j.string("direct_false")?,
        _ => j.null()?,
    }
    j.end_object()
}

pub const DECODERS: &[DecoderRegistration<'static>] = &[DecoderRegistration {
    source_decoder: None,
    format_id: FORMAT,
    decode: decode_json,
}];
