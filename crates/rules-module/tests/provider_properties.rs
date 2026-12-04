//! Totality and output-bound properties of the native provider ABI.
//!
//! `ergodis_invoke` is the only untrusted-pointer surface in the rule crate and
//! it had no generated coverage: the Python harness drives one scripted, valid
//! session. Here a random operation sequence runs against one live `Context`,
//! mixing valid and invalid operation codes, live, released, foreign-nonce and
//! wholly random handles, and output buffers that are routinely shorter than the
//! payload. Every call must return a declared status code, write no more than
//! the capacity it was given, leave `written` at zero on every rejection, and
//! never reach the `catch_unwind` guard.

use ergodis_contract::rule_contract::{parse_rules, Fact, Program, Relation, SCHEMA};
use ergodis_modules::{
    BUSY, CAPACITY, DESCRIBE, EXECUTE, INVALID, OK, PREPARE, RELEASE, STALE, UNSUPPORTED, WORKSPACE,
};
use ergodis_rules_module::provider::{ergodis_create, ergodis_destroy, ergodis_invoke};
use proptest::prelude::*;
use std::cell::Cell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Once;

/// Panics that unwound out of `Context::call` while a call was in flight.
static CAUGHT: AtomicUsize = AtomicUsize::new(0);
static HOOK: Once = Once::new();
thread_local! {
    /// Set only for the duration of one `ergodis_invoke` call.
    static ARMED: Cell<bool> = const { Cell::new(false) };
}

/// Count panics raised inside the ABI instead of printing them, and leave every
/// other panic (a failed `prop_assert`, for one) on the default hook.
fn watch_panics() {
    HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if ARMED.with(Cell::get) {
                CAUGHT.fetch_add(1, Ordering::Relaxed);
            } else {
                previous(info);
            }
        }));
    });
}

/// A small admitted min-plus source: shortest fork depth over a three-node path.
fn program() -> Vec<u8> {
    let source = Program {
        schema: SCHEMA.into(),
        semiring: "bounded-min-plus-u32".into(),
        stability: 0,
        domain: 3,
        relations: vec![
            Relation {
                name: "edge".into(),
                arity: 2,
                input: true,
            },
            Relation {
                name: "dist".into(),
                arity: 1,
                input: false,
            },
        ],
        facts: vec![
            Fact {
                relation: "dist".into(),
                tuple: vec![0],
                cost: 0,
            },
            Fact {
                relation: "edge".into(),
                tuple: vec![0, 1],
                cost: 1,
            },
            Fact {
                relation: "edge".into(),
                tuple: vec![1, 2],
                cost: 1,
            },
        ],
        rules: parse_rules("dist(y) :- dist(x), edge(x,y).").unwrap(),
        symmetries: vec![],
    };
    serde_json::to_vec(&source).unwrap()
}

/// Which handle a generated call should present.
#[derive(Clone, Copy, Debug)]
enum Handle {
    /// The handle kind this operation code actually expects, if one is live.
    Canonical,
    Null,
    LatestPlan,
    LatestWorkspace,
    AnyPlan(prop::sample::Index),
    AnyWorkspace(prop::sample::Index),
    Released(prop::sample::Index),
    ForeignNonce(prop::sample::Index),
    Raw(u64),
}

/// Which input payload a generated call should present.
#[derive(Clone, Debug)]
enum Payload {
    /// Whatever this operation code actually expects, so the valid paths of the
    /// ABI are reached often enough for the output bound to mean something.
    Canonical,
    Empty,
    Program,
    Selector(u32),
    /// The last certificate this session produced, behind a selector prefix.
    Replay(u32),
    Bytes(Vec<u8>),
}

fn handle() -> impl Strategy<Value = Handle> {
    prop_oneof![
        14 => Just(Handle::Canonical),
        2 => Just(Handle::Null),
        5 => Just(Handle::LatestPlan),
        5 => Just(Handle::LatestWorkspace),
        3 => any::<prop::sample::Index>().prop_map(Handle::AnyPlan),
        3 => any::<prop::sample::Index>().prop_map(Handle::AnyWorkspace),
        3 => any::<prop::sample::Index>().prop_map(Handle::Released),
        3 => any::<prop::sample::Index>().prop_map(Handle::ForeignNonce),
        3 => any::<u64>().prop_map(Handle::Raw),
    ]
}

fn payload() -> impl Strategy<Value = Payload> {
    prop_oneof![
        12 => Just(Payload::Canonical),
        4 => Just(Payload::Empty),
        5 => Just(Payload::Program),
        5 => (1u32..6).prop_map(Payload::Selector),
        4 => prop_oneof![Just(2u32), Just(4u32)].prop_map(Payload::Replay),
        3 => proptest::collection::vec(any::<u8>(), 0..48).prop_map(Payload::Bytes),
    ]
}

fn operation() -> impl Strategy<Value = u32> {
    prop_oneof![
        2 => Just(DESCRIBE),
        4 => Just(PREPARE),
        4 => Just(WORKSPACE),
        6 => Just(EXECUTE),
        3 => Just(RELEASE),
        2 => any::<u32>(),
    ]
}

fn capacity() -> impl Strategy<Value = usize> {
    prop_oneof![
        2 => Just(0usize),
        3 => 1usize..64,
        3 => 0usize..4097,
        4 => Just(4096usize),
    ]
}

/// Mutable bookkeeping so later calls can name handles the session really holds.
#[derive(Default)]
struct Session {
    plans: Vec<u64>,
    workspaces: Vec<u64>,
    released: Vec<u64>,
    certificate: Option<Vec<u8>>,
    support: Option<Vec<u8>>,
}

impl Session {
    fn resolve(&self, op: u32, choice: Handle) -> u64 {
        let pick = |pool: &[u64], index: prop::sample::Index| {
            if pool.is_empty() {
                0
            } else {
                pool[index.index(pool.len())]
            }
        };
        match choice {
            Handle::Canonical => match op {
                WORKSPACE => self.plans.last().copied().unwrap_or(0),
                EXECUTE => self.workspaces.last().copied().unwrap_or(0),
                RELEASE => self
                    .workspaces
                    .last()
                    .or(self.plans.last())
                    .copied()
                    .unwrap_or(0),
                _ => 0,
            },
            Handle::Null => 0,
            Handle::LatestPlan => self.plans.last().copied().unwrap_or(0),
            Handle::LatestWorkspace => self.workspaces.last().copied().unwrap_or(0),
            Handle::AnyPlan(index) => pick(&self.plans, index),
            Handle::AnyWorkspace(index) => pick(&self.workspaces, index),
            Handle::Released(index) => pick(&self.released, index),
            // Same slot, a nonce this context never issued.
            Handle::ForeignNonce(index) => {
                let live: Vec<u64> = self.plans.iter().chain(&self.workspaces).copied().collect();
                pick(&live, index) ^ (1u64 << 40)
            }
            Handle::Raw(raw) => raw,
        }
    }

    fn bytes(&self, op: u32, payload: &Payload, source: &[u8]) -> Vec<u8> {
        match payload {
            Payload::Canonical => match op {
                PREPARE => source.to_vec(),
                // Solve first, then replay what this session produced, so the
                // verify selectors are reached as well as the solve ones.
                EXECUTE => match &self.certificate {
                    None => 1u32.to_le_bytes().to_vec(),
                    Some(body) => [&2u32.to_le_bytes()[..], body].concat(),
                },
                _ => Vec::new(),
            },
            Payload::Empty => Vec::new(),
            Payload::Program => source.to_vec(),
            Payload::Selector(id) => id.to_le_bytes().to_vec(),
            Payload::Replay(2) => self.certificate.clone().map_or_else(
                || 2u32.to_le_bytes().to_vec(),
                |body| [&2u32.to_le_bytes()[..], &body].concat(),
            ),
            Payload::Replay(id) => self.support.clone().map_or_else(
                || id.to_le_bytes().to_vec(),
                |body| [&id.to_le_bytes()[..], &body].concat(),
            ),
            Payload::Bytes(bytes) => bytes.clone(),
        }
    }
}

/// Invoke the raw ABI with the panic watch armed, returning status and `written`.
///
/// `written` starts at a sentinel the ABI can never legitimately return, so a
/// call that fails to set it at all is visible.
fn invoke(context: *mut c_void, op: u32, handle: u64, input: &[u8], out: &mut [u8]) -> (u32, u32) {
    let mut written = u32::MAX;
    ARMED.with(|armed| armed.set(true));
    // SAFETY: the context is live and exclusively owned here, the two buffers
    // are distinct live allocations described by their own lengths, and
    // `written` is a live, writable, disjoint u32.
    let status = unsafe {
        ergodis_invoke(
            context,
            op,
            handle,
            input.as_ptr(),
            input.len() as u32,
            out.as_mut_ptr(),
            out.len() as u32,
            &mut written,
        )
    };
    ARMED.with(|armed| armed.set(false));
    (status, written)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 192, ..ProptestConfig::default() })]

    /// Every generated call returns a declared status, writes at most the
    /// capacity it was handed, reports zero bytes written on every rejection,
    /// and never trips the ABI's `catch_unwind` guard.
    #[test]
    fn provider_abi_is_total_and_respects_its_output_bound(
        nonce in 1u32..=u32::MAX,
        calls in proptest::collection::vec((operation(), handle(), payload(), capacity()), 1..14),
    ) {
        watch_panics();
        let source = program();
        let context = ergodis_create(nonce);
        prop_assert!(!context.is_null());
        // One scripted plan and workspace, so that generated EXECUTE and RELEASE
        // calls reach the real solve and verify paths instead of only ever
        // meeting an empty handle table. Everything after this is generated.
        let mut session = Session::default();
        let mut slot = [0u8; 8];
        let (status, written) = invoke(context, PREPARE, 0, &source, &mut slot);
        prop_assert_eq!((status, written), (OK, 8));
        session.plans.push(u64::from_le_bytes(slot));
        let (status, written) = invoke(context, WORKSPACE, session.plans[0], &[], &mut slot);
        prop_assert_eq!((status, written), (OK, 8));
        session.workspaces.push(u64::from_le_bytes(slot));

        let mut outcome = Ok(());
        for (op, choice, payload, capacity) in &calls {
            let handle = session.resolve(*op, *choice);
            let input = session.bytes(*op, payload, &source);
            let mut out = vec![0u8; *capacity];
            let (status, written) = invoke(context, *op, handle, &input, &mut out);
            let written = written as usize;

            let checked = (|| {
                prop_assert!(
                    matches!(status, OK | INVALID | STALE | CAPACITY | UNSUPPORTED | BUSY),
                    "undeclared status {status} from op {op}",
                );
                prop_assert!(
                    written <= *capacity,
                    "op {op} wrote {written} into a {capacity}-byte buffer",
                );
                if status != OK {
                    prop_assert_eq!(written, 0, "op {} reported {} bytes on status {}", op, written, status);
                }
                prop_assert_eq!(
                    CAUGHT.load(Ordering::Relaxed),
                    0,
                    "a panic unwound out of op {}",
                    op,
                );
                Ok(())
            })();
            if checked.is_err() {
                outcome = checked;
                break;
            }

            if status != OK {
                continue;
            }
            let body = &out[..written];
            match *op {
                PREPARE => session.plans.push(u64::from_le_bytes(body.try_into().unwrap())),
                WORKSPACE => session
                    .workspaces
                    .push(u64::from_le_bytes(body.try_into().unwrap())),
                RELEASE => {
                    session.released.push(handle);
                    session.plans.retain(|&h| h != handle);
                    session.workspaces.retain(|&h| h != handle);
                }
                EXECUTE => match input.first().copied() {
                    Some(1) => session.certificate = Some(body.to_vec()),
                    Some(3) => session.support = Some(body.to_vec()),
                    _ => {}
                },
                _ => {}
            }
        }
        // SAFETY: unique ownership of the context is transferred back here, and
        // no handle derived from it is used afterwards.
        unsafe { ergodis_destroy(context) };
        outcome?;
    }
}
