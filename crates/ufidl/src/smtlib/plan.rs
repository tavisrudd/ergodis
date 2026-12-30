//! Search plans chosen from the census signature by one table lookup.
//!
//! Each class is registered with a priority, the signature bits it requires,
//! the bits it forbids and its settings. A signature belongs to a class when
//! it has every required bit and no forbidden one. The table holds one byte
//! per signature value, the highest-priority class containing it; it is
//! built at compile time, and two classes of equal priority that share a
//! signature fail the build. Choosing a plan costs one load whatever the
//! number of classes.
//!
//! A plan changes only how the search runs, never what it answers: every
//! setting is one under which the search is exact, and a refutation at
//! lowering answers only when a top-level conjunct is the constant false,
//! with a certificate the verifier checks.

use super::census::{bit, Signature};
use super::SmtOptions;
use crate::cdcl::{CdclOptions, CongruenceMode};

/// How a class's checks are decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Route {
    /// The CDCL(T) search, with the class's settings.
    Search,
    /// `unsat` with [`crate::contract::UnsatProof::DirectFalse`] and no
    /// search: a top-level conjunct is the constant false. The search
    /// reaches the same answer only after converting every assertion to
    /// normal form and clauses.
    Refuted,
    /// Enumerate the cases of the finite domains, evaluating the functions
    /// through their tables ([`super::tabled`]); if that refuses, the search
    /// with the class's settings.
    Tabled,
    /// Search the variables' intervals and the functions' table cells
    /// ([`super::distinct`]); if that refuses, the search with the class's
    /// settings.
    Distinct,
}

/// What a class sets for its checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Settings {
    pub(super) route: Route,
    /// The congruence mode, or `None` to keep the caller's.
    pub(super) congruence: Option<CongruenceMode>,
    /// Race the two congruence modes when the caller allows a second thread.
    pub(super) race_with_threads: bool,
    /// Decide with the two congruence modes taking turns
    /// ([`crate::cdcl::check_vc_cdcl_portfolio`]), unless the caller pinned
    /// the congruence mode or asked for a race.
    pub(super) portfolio: bool,
}

/// A registered class of inputs.
#[derive(Clone, Copy, Debug)]
pub(super) struct Class {
    /// What the class recognizes.
    pub(super) name: &'static str,
    pub(super) priority: u8,
    pub(super) required: u16,
    pub(super) forbidden: u16,
    pub(super) settings: Settings,
}

const KEEP: Settings = Settings {
    route: Route::Search,
    congruence: None,
    race_with_threads: false,
    portfolio: false,
};

/// Bits that mark an input outside every finite-structure class: wide
/// literals, uninterpreted sorts, macros and Boolean symbols.
const GENERAL_TRAITS: u16 = bit::WIDE | bit::SORT | bit::MACRO | bit::BOOLSYM;

/// The registered classes. The first is the general search, which every
/// signature matches at the lowest priority. The wide bit excludes
/// finite-structure classes; check setup selects the wide search for it.
pub(super) const CLASSES: [Class; 5] = [
    Class {
        name: "general",
        priority: 0,
        required: 0,
        forbidden: 0,
        settings: KEEP,
    },
    Class {
        name: "constant-false-conjunct",
        priority: 40,
        required: bit::TOPFALSE,
        forbidden: 0,
        settings: Settings {
            route: Route::Refuted,
            ..KEEP
        },
    },
    Class {
        name: "tabled-functions-small-domains",
        priority: 25,
        required: bit::ALLTABLED | bit::SMALLDOM,
        forbidden: GENERAL_TRAITS,
        settings: Settings {
            route: Route::Tabled,
            congruence: Some(CongruenceMode::Early),
            ..KEEP
        },
    },
    Class {
        name: "bounded-distinct-variables",
        priority: 20,
        required: bit::TERMDOM | bit::VARCLIQUE | bit::ALLBOUNDED,
        forbidden: GENERAL_TRAITS | bit::NONUNARY | bit::CONSTAPP,
        settings: Settings {
            route: Route::Distinct,
            congruence: Some(CongruenceMode::Complete),
            ..KEEP
        },
    },
    // Early congruence decides most unsatisfiable inputs of this class in
    // about half the work and costs some satisfiable ones dearly, and no
    // statistic tells the two apart early in the run, so the two modes take
    // turns.
    Class {
        name: "constant-argument-applications",
        priority: 15,
        required: bit::CONSTAPP,
        forbidden: GENERAL_TRAITS | bit::ITEBOOL,
        settings: Settings {
            portfolio: true,
            ..KEEP
        },
    },
];

/// Signature values the table covers.
pub(super) const SIGNATURES: usize = 1 << bit::COUNT;

/// Two classes of equal priority that share a signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Tie {
    pub(super) first: usize,
    pub(super) second: usize,
    pub(super) signature: u16,
}

/// The class index of every signature: the highest-priority class whose
/// cube contains it.
pub(super) const fn build(classes: &[Class]) -> Result<[u8; SIGNATURES], Tie> {
    let mut table = [0u8; SIGNATURES];
    let mut best = [-1i16; SIGNATURES];
    let mut c = 0;
    while c < classes.len() {
        let class = &classes[c];
        let mut s = 0;
        while s < SIGNATURES {
            let sig = s as u16;
            if sig & class.required == class.required && sig & class.forbidden == 0 {
                let p = class.priority as i16;
                if p == best[s] {
                    return Err(Tie {
                        first: table[s] as usize,
                        second: c,
                        signature: sig,
                    });
                }
                if p > best[s] {
                    best[s] = p;
                    table[s] = c as u8;
                }
            }
            s += 1;
        }
        c += 1;
    }
    Ok(table)
}

/// The plan table of [`CLASSES`].
pub(super) const TABLE: [u8; SIGNATURES] = match build(&CLASSES) {
    Ok(t) => t,
    Err(_) => panic!("two classes of equal priority share a signature"),
};

/// Values of the settled bits.
const SETTLED_VALUES: usize = (bit::SETTLED as usize) + 1;

/// For each value of the settled bits: whether some value of the end bits
/// can still change the plan, for these settled bits or any that may be set
/// later. Settled bits are only ever set, so once this is false it stays
/// false, and the census may stop gathering the end facts.
pub(super) const fn gather_table(table: &[u8; SIGNATURES]) -> [bool; SETTLED_VALUES] {
    let mut out = [false; SETTLED_VALUES];
    let mut p = 0;
    while p < SETTLED_VALUES {
        let mut matters = false;
        let mut tf = 0;
        while tf < 2 {
            let base = p as u16 | if tf == 1 { bit::TOPFALSE } else { 0 };
            let mut e = 0u16;
            // Every subset of the end bits.
            loop {
                if table[(base | e) as usize] != table[base as usize] {
                    matters = true;
                }
                if e == bit::END {
                    break;
                }
                e = (e.wrapping_sub(bit::END)) & bit::END;
            }
            tf += 1;
        }
        out[p] = matters;
        p += 1;
    }
    // Close over supersets: from the fullest value down, a value matters
    // when any value with one more settled bit does.
    let mut p = SETTLED_VALUES;
    while p > 0 {
        p -= 1;
        let mut b = 0;
        while b < 7 {
            let q = p | (1 << b);
            if q != p && out[q] {
                out[p] = true;
            }
            b += 1;
        }
    }
    out
}

const GATHER: [bool; SETTLED_VALUES] = gather_table(&TABLE);

/// Whether the census should still gather the end facts, given the settled
/// bits seen so far.
pub(super) fn gathers(seen: u16) -> bool {
    GATHER[(seen & bit::SETTLED) as usize]
}

/// The class of `sig`.
pub(super) fn class(sig: Signature) -> &'static Class {
    &CLASSES[TABLE[(sig.0 as usize) & (SIGNATURES - 1)] as usize]
}

/// How one check is decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Routed {
    pub(super) route: Route,
    pub(super) search: CdclOptions,
    /// Race the two congruence modes ([`crate::cdcl::check_vc_cdcl_race`]).
    pub(super) race: bool,
    /// Let the two congruence modes take turns
    /// ([`crate::cdcl::check_vc_cdcl_portfolio`]).
    pub(super) portfolio: bool,
}

impl Routed {
    /// The searches that run at once, each with its own normal form and
    /// clauses.
    pub(super) fn searches(&self) -> usize {
        1 + usize::from(self.race)
    }
}

/// How a check of `class` is decided under the caller's `options`. With
/// routing off, or for a class that sets nothing, the caller's settings
/// stand. A congruence mode the caller pinned stays, and the caller's race
/// is never taken away.
pub(super) fn route(class: &Class, options: &SmtOptions) -> Routed {
    let mut routed = Routed {
        route: Route::Search,
        search: options.search,
        race: options.race,
        portfolio: false,
    };
    if !options.routing {
        return routed;
    }
    let s = class.settings;
    routed.route = s.route;
    if let (Some(mode), false) = (s.congruence, options.pinned_congruence) {
        routed.search.congruence = mode;
    }
    routed.race |= s.race_with_threads && options.parallel;
    routed.portfolio = s.portfolio && !options.pinned_congruence && !routed.race;
    routed
}

#[cfg(test)]
mod tests;
