//! The WebAssembly module inside the `ergodis` npm package: one JSON request
//! in, one JSON reply out.
//!
//! The host calls `reserve(length)`, writes the request's UTF-8 bytes at the
//! returned address, calls `solve()` for the reply's length and reads the
//! reply at `reply()`. The module imports nothing from its host.

use std::cell::RefCell;

use ergodis::allocation_io::{self, AssignOutput, AssignStop, SelectOutput};
use ergodis::rule_io::{self, RuleAnswer, RuleRefusal};
use ergodis::ScheduleLimits;
use ergodis_report::Report;
use ergodis_ufidl::{SmtOptions, SmtResult, SmtSession, SolveLimits};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Assign {
        problem: Box<RawValue>,
        max_work: Option<u64>,
    },
    Select {
        problem: Box<RawValue>,
        check: bool,
    },
    Smt {
        script: String,
    },
    Reachable {
        problem: Box<RawValue>,
        support: bool,
    },
    LeastCosts {
        problem: Box<RawValue>,
        support: bool,
    },
}

/// An error is a whole report, in the form [`Report::document`] gives it.
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Reply<T, E> {
    Answer(T),
    Error(E),
}

/// A limit's report with the best plan found before it, as
/// `{"error": report, "best": plan}`.
#[derive(Serialize)]
struct Stopped<E> {
    error: E,
    best: Box<AssignOutput>,
}

/// [`allocation_io::SelectAnswer`] with its values as decimal text, because
/// `JSON.parse` rounds integers beyond 2^53.
#[derive(Serialize)]
struct Selection {
    budget: u32,
    values: Vec<String>,
    cost: u32,
    choices: Vec<Option<u32>>,
    certificate_checked: bool,
}

fn selections(output: SelectOutput) -> Vec<Selection> {
    let answers = output.answers.into_iter();
    let selections = answers.map(|answer| Selection {
        budget: answer.budget,
        values: answer.values.iter().map(i64::to_string).collect(),
        cost: answer.cost,
        choices: answer.choices,
        certificate_checked: answer.certificate_checked,
    });
    selections.collect()
}

/// What the script printed and answered, its integers as decimal text.
/// An error comes with the part of the script that its excerpt shows.
fn smt(script: &str) -> Result<SmtResult<String>, (Report, &str)> {
    let options = SmtOptions::new(SolveLimits::governed(None));
    let mut checks = Vec::new();
    let result = SmtSession::new(options).run_script_with(script, &mut |check| {
        checks.extend(check.outcome(ToString::to_string));
    });
    let answered = SmtResult::new(&result, checks);
    result.map(|_| answered).map_err(|error| {
        let shown = script.get(..error.excerpt_end as usize).unwrap_or(script);
        (error.report, shown)
    })
}

/// A rule answer with its labels as text, because `JSON.parse` rounds
/// integers beyond 2^53.
#[derive(Serialize)]
struct RuleReply {
    /// Whether the labels stand for integers.
    integer_labels: bool,
    #[serde(flatten)]
    answer: RuleAnswer,
}

fn rules(outcome: Result<RuleAnswer, RuleRefusal>) -> Vec<u8> {
    match outcome {
        Ok(mut answer) => encode(Ok(RuleReply {
            integer_labels: answer.decimal_labels(),
            answer,
        })),
        Err(RuleRefusal { report, source }) => encode::<()>(Err((report, &source))),
    }
}

/// The reply; a report comes with the text that its places point into.
fn encode<T: Serialize>(outcome: Result<T, (Report, &str)>) -> Vec<u8> {
    let reply = match outcome {
        Ok(answer) => serde_json::to_vec(&Reply::<_, ()>::Answer(answer)),
        Err((report, source)) => {
            serde_json::to_vec(&Reply::<(), _>::Error(report.document(Some(source))))
        }
    };
    reply.expect("a reply of texts, numbers and lists serializes")
}

/// Shortest `assign` request that [`make_room`] acts on, so that small calls
/// leave the memory small.
const ROOM_FROM: usize = 1 << 20;
/// Bytes of room for each byte of an `assign` request. Most long lists need 5
/// to 13 to be read and planned: the fewer numbers in a job and the shorter
/// they are, the more. Jobs of one option with loads of one digit need up to
/// about 30, and the memory then grows further as it is needed.
const ROOM_FACTOR: usize = 13;

/// Grows the memory once for a request of `length` bytes. The allocator keeps
/// the room of the block freed here. Without it, reading a long list grows the
/// memory a page or two at a time, and V8 collects its whole heap again and
/// again as the growths add up. When the engine refuses the block, or a request
/// above about 165 MB would need more than one block can have, the memory grows
/// as it is needed.
fn make_room(length: usize) {
    if length >= ROOM_FROM {
        let mut room = Vec::<u8>::new();
        let _ = room.try_reserve_exact(length.saturating_mul(ROOM_FACTOR));
        // An allocation that nothing reads could be left out of the build.
        drop(std::hint::black_box(room));
    }
}

fn answer(request: &[u8]) -> Vec<u8> {
    let request = match serde_json::from_slice(request) {
        Ok(request) => request,
        Err(error) => return encode::<()>(Err((Report::fault(error), ""))),
    };
    match request {
        Request::Assign { problem, max_work } => {
            make_room(problem.get().len());
            let limits = ScheduleLimits {
                max_work: max_work.unwrap_or(u64::MAX),
                timeout: None,
            };
            let answer = allocation_io::assign_or_best(problem.get().as_bytes(), false, limits);
            match answer {
                Err(AssignStop {
                    report,
                    best: Some(best),
                }) => {
                    let error = report.document(Some(problem.get()));
                    let reply = serde_json::to_vec(&Stopped { error, best });
                    reply.expect("a reply of texts, numbers and lists serializes")
                }
                answer => encode(answer.map_err(|stop| (stop.report, problem.get()))),
            }
        }
        Request::Select { problem, check } => {
            let output = allocation_io::select(problem.get().as_bytes(), check);
            let output = output.map(selections);
            encode(output.map_err(|report| (report, problem.get())))
        }
        Request::Smt { script } => encode(smt(&script)),
        Request::Reachable { problem, support } => {
            rules(rule_io::reachable(problem.get().as_bytes(), support))
        }
        Request::LeastCosts { problem, support } => {
            rules(rule_io::least_costs(problem.get().as_bytes(), support))
        }
    }
}

thread_local! {
    /// The request until `solve` takes it, then the reply.
    static BUFFER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Make room for a request of `length` bytes and return its address.
#[no_mangle]
pub extern "C" fn reserve(length: usize) -> *mut u8 {
    BUFFER.with_borrow_mut(|buffer| {
        *buffer = vec![0; length];
        buffer.as_mut_ptr()
    })
}

/// Answer the request and return the reply's length.
#[no_mangle]
pub extern "C" fn solve() -> usize {
    let request = BUFFER.take();
    let reply = answer(&request);
    let length = reply.len();
    BUFFER.set(reply);
    length
}

/// The address of the latest reply.
#[no_mangle]
pub extern "C" fn reply() -> *const u8 {
    BUFFER.with_borrow(|buffer| buffer.as_ptr())
}

#[cfg(test)]
mod tests;
