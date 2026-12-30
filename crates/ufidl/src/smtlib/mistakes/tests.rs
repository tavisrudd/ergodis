use super::super::{Refusal, SmtError, SmtFlow, SmtOptions, SmtSession};
use crate::test_cnf::XorShift;
use ergodis_report::{Diagnostic, Kind, Place, Report};

thread_local! {
    /// The nodes looked at to find what is in doubt.
    static STEPS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

pub(super) fn step() {
    STEPS.set(STEPS.get() + 1);
}

/// How many scripts each generated test makes.
const ROUNDS: usize = 250;

/// Scripts without a mistake, with a space between tokens.
const SCRIPTS: [&str; 3] = [
    "( set-logic QF_UFLIA ) ( declare-sort S 0 ) ( declare-const a S ) \
    ( declare-const x Int ) ( declare-const |p,q| Bool ) ( declare-fun f ( Int S ) Int ) \
    ( declare-fun g ( S ) Bool ) \
    ( define-fun m ( ( v Int ) ( w S ) ) Int ( ite ( g w ) ( + v x ) ( f v w ) ) ) \
    ( define-fun d ( ) Bool ( or |p,q| ( < x 3 ) ) ) ( check-sat ) ( push 1 ) \
    ( declare-const b S ) ( assert ( ! ( distinct a b ) :named n ) ) \
    ( assert ( let ( ( y ( m 1 a ) ) ( z d ) ) ( and z ( = y ( m 2 b ) ( - y ) ) ) ) ) \
    ( check-sat ) ( push 1 ) ( declare-const c Int ) ( push 1 ) \
    ( assert ( => ( g a ) ( >= ( * 2 c ) ( f c b ) ) false ) ) ( pop 1 ) \
    ( assert ( = c x ) ) ( pop 2 ) ( declare-const b Bool ) ( assert ( and b |p,q| ) ) \
    ( assert ( = ( f 1 a ) ( m 1 a ) ) ) ( check-sat )",
    "( set-option :global-declarations true ) ( push 1 ) ( declare-const x Int ) \
    ( declare-const y Int ) ( pop 1 ) ( assert ( < x y ) ) \
    ( push 1 ) ( declare-sort T 0 ) ( declare-fun h ( T Int ) T ) ( declare-const t T ) \
    ( assert ( = ( h t 1 ) t ) ) ( push 1 ) ( define-fun k ( ( x T ) ) T ( h x y ) ) \
    ( assert ( distinct ( k t ) ( ite ( > y 2 ) t ( k t ) ) ) ) ( check-sat ) ( pop 2 ) \
    ( declare-sort U 0 ) ( declare-const r U ) ( declare-const s U ) ( assert ( = s r ) ) \
    ( push 1 ) ( define-fun z ( ) Int ( - x y ) ) ( assert ( let ( ( w z ) ) ( >= w z ) ) ) \
    ( pop 1 ) ( define-fun b ( ) Bool ( = s r ) ) ( assert ( or b ( not b ) ) ) ( check-sat ) \
    ( assert ( > ( * 3 x ) ( - y 1 ) ) ) ( check-sat )",
    "( declare-fun p ( Int ) Bool ) ( declare-fun q ( Bool Bool ) Int ) ( declare-fun c0 ( ) Int ) \
    ( define-fun big ( ( n Int ) ) Bool ( > n 100 ) ) ( define-fun both ( ( n Int ) ( b Bool ) ) Bool ( and ( big n ) b ( p n ) ) ) \
    ( assert ( both c0 true ) ) ( check-sat ) ( push 1 ) ( define-fun two ( ) Int 2 ) \
    ( assert ( = ( q ( p two ) false ) ( * two c0 ) ) ) ( push 1 ) ( declare-const e Bool ) \
    ( assert ( = e ( both two e ) ) ) ( pop 1 ) ( declare-const e Int ) ( assert ( distinct e two c0 ) ) \
    ( pop 1 ) ( declare-sort E 0 ) ( declare-fun of ( E ) Int ) ( declare-const e E ) ( declare-const e2 E ) \
    ( assert ( => ( = e e2 ) ( = ( of e ) ( of e2 ) ) ) ) ( check-sat ) ( define-fun two ( ) Bool false ) \
    ( assert ( ite two ( p 1 ) ( p 2 ) ) ) ( check-sat ) ( exit )",
];

/// Without a solver's work, since only mistakes matter here.
fn session() -> SmtSession {
    SmtSession::default()
}

fn mistakes(script: &str) -> Vec<Diagnostic> {
    match session().run_script(script) {
        Ok(_) => Vec::new(),
        Err(error) => error.report.diagnostics,
    }
}

/// `script` given in one part, as from a pipe, so that only its first mistake
/// is looked for.
fn first_mistake(session: &mut SmtSession, script: &str) -> Option<SmtError> {
    let mut stream = session.stream();
    let given = stream.give(script.as_bytes(), &mut |_| true, &mut |_| {});
    match given {
        Err(error) => Some(error),
        Ok(SmtFlow::Exited) => None,
        Ok(_) => stream.end(Vec::new(), &mut |_| true, &mut |_| {}).err(),
    }
}

/// What a mistake is and where: its code, line and column, and message.
fn identity(mistake: &Diagnostic) -> (&'static str, usize, usize, &str) {
    let Some(Place::Span(span)) = &mistake.place else {
        panic!("no place in {mistake:?}");
    };
    (mistake.code, span.line, span.column, &mistake.message)
}

/// Whether two messages speak of the same thing: they are equal, or quote a
/// name in common.
fn same_names(a: &str, b: &str) -> bool {
    let names = |text: &str| -> Vec<String> {
        let quoted = text.split('`').skip(1).step_by(2);
        let words = quoted.flat_map(|part| part.split([' ', '(', ')']));
        let names = words.filter(|w| !w.is_empty() && !super::is_reserved(w));
        names.map(str::to_owned).collect()
    };
    let b_names = names(b);
    a == b || names(a).iter().any(|name| b_names.contains(name))
}

/// One change to a script of [`SCRIPTS`]: what replaces some of its words.
#[derive(Clone, Debug)]
struct Edit(Vec<(usize, String)>);

const ODD: [&str; 26] = [
    "( )",
    "( pop 1 )",
    "( push 1 )",
    "( exit )",
    "( get-value ( x ) )",
    "( declare-const c Int )",
    "0",
    "2",
    "99999999999999999999999",
    ":k",
    "\"s\"",
    "1.5",
    "-5",
    "Int",
    "Bool",
    "Real",
    "true",
    "mod",
    "xor",
    "forall",
    "unknown",
    "psuh",
    "check-sta",
    "( push 1",
    "( reset )",
    "a",
];

fn edit(rng: &mut XorShift, words: &[&str]) -> Edit {
    let mut below = |count: usize| rng.below(count as u64) as usize;
    let at = below(words.len() - 1);
    let any = match below(2) {
        0 => ODD[below(ODD.len())],
        _ => words[below(words.len())],
    };
    Edit(match below(6) {
        0 => vec![(at, String::new())],
        1 => vec![(at, format!("{} {any}", words[at]))],
        2 => vec![
            (at, words[at + 1].to_owned()),
            (at + 1, words[at].to_owned()),
        ],
        3 => {
            // Move a closing bracket of the command that holds the word.
            let command = command_around(words, at);
            let closing: Vec<_> = command.clone().filter(|&i| words[i] == ")").collect();
            let from = closing[below(closing.len())];
            let to = command.start + below(command.len());
            if to == from {
                return Edit(Vec::new());
            }
            vec![(from, String::new()), (to, format!("{} )", words[to]))]
        }
        _ => vec![(at, any.to_owned())],
    })
}

/// The words of the top-level command that holds the one at `at`.
fn command_around(words: &[&str], at: usize) -> std::ops::Range<usize> {
    let (mut start, mut depth) = (0, 0);
    for (i, word) in words.iter().enumerate() {
        depth += i32::from(*word == "(") - i32::from(*word == ")");
        if depth == 0 {
            if i >= at {
                return start..i + 1;
            }
            start = i + 1;
        }
    }
    panic!("the brackets of {words:?} do not match");
}

/// The words with `edits` applied. A changed word stays in its place, so lines
/// and columns can be compared: each word is padded to the same width whatever
/// stands there.
fn edited(words: &[&str], edits: &[Edit]) -> String {
    let mut out: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    for (at, new) in edits.iter().flat_map(|Edit(changes)| changes) {
        out[*at].clone_from(new);
    }
    out.iter().map(|word| format!("{word:<28}")).collect()
}

/// Whether two edits touch the same words or words side by side.
fn overlap(Edit(a): &Edit, Edit(b): &Edit) -> bool {
    a.iter()
        .any(|(i, _)| b.iter().any(|(j, _)| i.abs_diff(*j) < 2))
}

#[test]
fn one_change_is_reported_once() {
    let scripts = SCRIPTS.map(|script| script.split_whitespace().collect::<Vec<_>>());
    for words in &scripts {
        assert_eq!(mistakes(&edited(words, &[])), []);
    }
    let mut rng = XorShift(0x9e37_79b9_7f4a_7c15);
    let mut refused = 0;
    for round in 0..2 * ROUNDS {
        let words = &scripts[round % 3];
        let edit = edit(&mut rng, words);
        let script = edited(words, std::slice::from_ref(&edit));
        let found = mistakes(&script);
        assert!(found.len() < 2, "{edit:?}: {found:#?}");
        refused += found.len();
    }
    assert!(refused > 200, "{refused}");
}

/// Undoes the changes of a script one at a time. Whichever change is undone,
/// when the first mistake goes away with it, some of the changes left still
/// cause every other one: they give a mistake at the same place, or the same one
/// at another, unless one that was not reported yet now comes before it.
#[test]
fn a_mistake_stays_when_the_ones_before_it_are_corrected() {
    let scripts = SCRIPTS.map(|script| script.split_whitespace().collect::<Vec<_>>());
    let mut rng = XorShift(0xd1b5_4a32_d192_ed03);
    let (mut several, mut wrong) = (0, Vec::new());
    for round in 0..ROUNDS / 2 {
        let words = &scripts[round % 3];
        let mut edits: Vec<Edit> = Vec::new();
        while edits.len() < 3 {
            let new = edit(&mut rng, words);
            if !edits.iter().any(|old| overlap(old, &new)) {
                edits.push(new);
            }
        }
        // What each choice of the changes reports; bit `i` stands for change `i`.
        let reports: Vec<_> = (0..1usize << edits.len())
            .map(|chosen| {
                let some = edits.iter().enumerate();
                let some = some.filter(|(i, _)| chosen >> i & 1 == 1);
                let some: Vec<Edit> = some.map(|(_, edit)| edit.clone()).collect();
                mistakes(&edited(words, &some))
            })
            .collect();
        for chosen in 1..reports.len() {
            let Some((first, rest)) = reports[chosen].split_first() else {
                continue;
            };
            several += usize::from(!rest.is_empty());
            for i in (0..edits.len()).filter(|i| chosen >> i & 1 == 1) {
                let left = chosen & !(1 << i);
                // A bracket that another change balanced hides the rest.
                let hides = |m: &Diagnostic| {
                    identity(m) == identity(first)
                        || ["unclosed-bracket", "extra-bracket"].contains(&m.code)
                };
                if reports[left].iter().any(hides) {
                    continue;
                }
                for mistake in rest {
                    let at = identity(mistake).2;
                    let same = |m: &Diagnostic| {
                        let (code, _, place, message) = identity(m);
                        let thing = code == mistake.code && same_names(message, &mistake.message);
                        thing || place == at
                    };
                    // The correction can uncover an earlier mistake that puts
                    // this one in doubt.
                    let uncovered = |m: &Diagnostic| {
                        let known = reports[chosen]
                            .iter()
                            .any(|old| identity(old) == identity(m));
                        !known && identity(m).2 < at
                    };
                    if reports[left].iter().any(uncovered) {
                        continue;
                    }
                    let mut parts = (0..reports.len()).filter(|part| part & !left == 0);
                    if !parts.any(|part| reports[part].iter().any(same)) {
                        let mistake = identity(mistake);
                        wrong.push(format!(
                            "without {i} of {edits:?} ({chosen:b}): {mistake:?}"
                        ));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(several > 20, "{several}");
}

/// The top-level commands of the first of [`SCRIPTS`].
fn commands() -> Vec<String> {
    let (mut out, mut open, mut depth) = (Vec::new(), String::new(), 0);
    for word in SCRIPTS[0].split_whitespace() {
        depth += i32::from(word == "(") - i32::from(word == ")");
        open += word;
        open += " ";
        if depth == 0 {
            out.push(std::mem::take(&mut open));
        }
    }
    out
}

/// Mistakes that have nothing to do with each other: the names they use are
/// used nowhere else. Each is on the last of its lines.
fn planted(kind: u64, k: usize) -> (String, &'static str) {
    let int = format!("(declare-const u{k} Int)\n");
    match kind {
        0 => (format!("(assert (> u{k} 0))"), "unknown-symbol"),
        1 => (format!("{int}(assert (> u{k} true))"), "type-mismatch"),
        2 => (
            format!("{int}(assert (= (mod u{k} 3) 1))"),
            "unsupported-operator",
        ),
        3 => (format!("{int}(assert (> (* 2 u{k} u{k}) 4))"), "nonlinear"),
        4 => (format!("(declare-const u{k} T{k})"), "unknown-type"),
        5 => (format!("(get-value (u{k}))"), "unsupported-command"),
        6 => (
            format!("(declare-fun u{k} (Int) Int)\n(assert (> (u{k} 1 2) 0))"),
            "argument-count",
        ),
        7 => (format!("(assert (let ((u{k} 1))))"), "term-shape"),
        8 => ("(assert (> 1.5 2))".into(), "unsupported-literal"),
        9 => (
            format!("(define-fun u{k} ((v{k} Int)) Bool v{k})"),
            "type-mismatch",
        ),
        10 => ("(check-sat 1)".into(), "command-shape"),
        11 => (
            format!("(assert (let ((u{k} true)) (! u{k} :named v{k})))"),
            "label-scope",
        ),
        _ => ("(asert (> 1 0))".into(), "unknown-command"),
    }
}

#[test]
fn mistakes_that_share_nothing_are_all_found() {
    let commands = commands();
    let mut rng = XorShift(0x5EED_CAFE_1602_BEEF);
    for _ in 0..ROUNDS {
        let count = 2 + rng.below(6) as usize;
        let mut places: Vec<_> = (0..count)
            .map(|_| rng.below(commands.len() as u64 + 1) as usize)
            .collect();
        places.sort_unstable();
        let (mut script, mut expected) = (String::new(), Vec::new());
        for (at, command) in commands.iter().map(Some).chain([None]).enumerate() {
            for (k, _) in places.iter().enumerate().filter(|&(_, &place)| place == at) {
                let (text, code) = planted(rng.below(13), k);
                script += &text;
                expected.push((code, script.lines().count()));
                script += "\n";
            }
            script.extend(command.into_iter().flat_map(|command| [&**command, "\n"]));
        }
        let report = session().run_script(&script).expect_err(&script).report;
        let found: Vec<_> = report
            .diagnostics
            .iter()
            .map(|m| (identity(m).0, identity(m).1))
            .collect();
        assert_eq!(found, expected[..count.min(5)], "{script}");
        assert_eq!(report.omitted as usize, count.saturating_sub(5), "{script}");
    }
}

/// A session goes on after a mistake as if the script had ended there.
#[test]
fn looking_for_more_mistakes_leaves_the_session_as_the_first_did() {
    let scripts = SCRIPTS.map(|script| script.split_whitespace().collect::<Vec<_>>());
    let mut rng = XorShift(0x9e37_79b9_7f4a_7c15);
    let mut several = 0;
    for round in 0..2 * ROUNDS {
        let words = &scripts[round % 3];
        let edits = [edit(&mut rng, words), edit(&mut rng, words)];
        if overlap(&edits[0], &edits[1]) {
            continue;
        }
        let script = edited(words, &edits);
        // An earlier script gives the session names and templates of its own.
        let session = || {
            let mut session = session();
            let earlier = "(define-fun e ((v Int)) Int (+ v 1)) (push 1)";
            session.run_script(earlier).unwrap();
            session
        };
        let Some(stop) = first_mistake(&mut session(), &script) else {
            continue;
        };
        let (mut all, mut first) = (session(), session());
        let Err(error) = all.run_script(&script) else {
            continue;
        };
        if matches!(error.reason, Refusal::Read(_)) {
            continue;
        }
        several += usize::from(error.report.diagnostics.len() > 1);
        let ended = first.run_script(&script[..stop.excerpt_end as usize]);
        let ended = ended.expect_err("the script ends with its first mistake");
        assert_eq!(error.reason, ended.reason, "{edits:?}");
        assert_eq!(error.offset, ended.offset, "{edits:?}");
        assert_eq!(error.report.output, ended.report.output, "{edits:?}");
        assert_eq!(error.report.diagnostics[0], ended.report.diagnostics[0]);
        assert_eq!(all.syms, first.syms, "{edits:?}");
        assert_eq!(all.terms, first.terms, "{edits:?}");
        assert_eq!(all.assertions, first.assertions, "{edits:?}");
        assert_eq!(all.definitions.len(), first.definitions.len(), "{edits:?}");
        assert_eq!(all.template_values.len(), first.template_values.len());
        assert_eq!(all.ite_ids.len(), first.ite_ids.len(), "{edits:?}");
        assert_eq!(all.app_ids, first.app_ids, "{edits:?}");
        assert_eq!(all.checks, first.checks, "{edits:?}");
        assert_eq!(
            all.census.signature(),
            first.census.signature(),
            "{edits:?}"
        );
        assert_eq!(all.templates.nodes, first.templates.nodes, "{edits:?}");
        assert_eq!(all.templates.macros.len(), first.templates.macros.len());
        for next in [
            "(get-model)",
            "(declare-const last Int) (assert (= last (e 1))) (check-sat) (get-model)",
            "(pop 1) (check-sat) (get-model)",
        ] {
            assert_eq!(
                all.run_script(next),
                first.run_script(next),
                "{edits:?} {next}"
            );
        }
    }
    assert!(several > 20, "{several}");
}

#[test]
fn a_script_given_in_parts_reports_only_its_first_mistake() {
    let script = "(assert p) (assert (> 1 true)) (check-sat 1)";
    let mut session = session();
    let mut stream = session.stream();
    let error = stream.end(script.into(), &mut |_| true, &mut |_| {});
    assert_eq!(error.unwrap_err().report.diagnostics.len(), 3);
    drop(stream);
    let error = first_mistake(&mut session, script).unwrap();
    assert_eq!(error.report.diagnostics.len(), 1);
    // The parts decide, and not how much of the text has come.
    let mut stream = session.stream();
    assert!(stream.give(b"(asse", &mut |_| true, &mut |_| {}).is_ok());
    let rest = script[5..].into();
    let error = stream.end(rest, &mut |_| true, &mut |_| {}).unwrap_err();
    assert_eq!(error.report.diagnostics.len(), 1);
}

#[test]
fn a_limit_is_reported_alone() {
    for (script, codes) in [
        ("(push 99999999) (assert p)", &["push-levels"][..]),
        (
            "(assert p) (push 99999999) (assert (> 1 true))",
            &["unknown-symbol", "type-mismatch"],
        ),
    ] {
        let found: Vec<_> = mistakes(script).iter().map(|m| m.code).collect();
        assert_eq!(found, codes, "{script}");
    }
    // The copy of the names is charged to the memory budget.
    let script = "(assert p) (assert (> 1 true))";
    for (budget, count) in [(1 << 20, 2), (1, 1)] {
        let mut options = SmtOptions::default();
        options.limits.max_learned_bytes = budget;
        let error = SmtSession::new(options).run_script(script).unwrap_err();
        assert_eq!(error.report.diagnostics.len(), count, "{budget}");
    }
}

#[test]
fn a_search_that_the_deadline_ends_gives_no_count() {
    let mut report = Report::from(Diagnostic::new(Kind::Input, "term-shape", "a"));
    report.omitted = 7;
    super::stop_counting(&mut report);
    assert_eq!(report.omitted, 0);
    let text = "error[term-shape]: a\n\nerror[timeout]: there are more mistakes, \
                but the timeout passed before all were counted";
    assert_eq!(report.to_string(), text);
    // Without a number left out, there may be no more.
    let mut report = Report::from(Diagnostic::new(Kind::Input, "term-shape", "a"));
    super::stop_counting(&mut report);
    let text = "error[term-shape]: a\n\nerror[timeout]: the timeout passed before \
                the rest of the script was searched for mistakes";
    assert_eq!(report.to_string(), text);
}

#[test]
fn a_mistake_past_the_deadline_says_that_the_rest_was_not_searched() {
    let codes = |script: &str, wait: std::time::Duration| {
        let mut options = SmtOptions::default();
        let deadline = std::time::Instant::now() + wait;
        options.limits.deadline = Some(deadline);
        let mut sleep = |_: &super::super::SmtCheck<'_>| {
            std::thread::sleep(deadline.saturating_duration_since(std::time::Instant::now()));
        };
        let run = SmtSession::new(options).run_script_with(script, &mut sleep);
        let report = run.map_err(|error| error.report).err()?;
        Some(
            report
                .diagnostics
                .iter()
                .map(|m| m.code)
                .collect::<Vec<_>>(),
        )
    };
    for (script, expected) in [
        (
            "(check-sat) (assert p) (assert (> 1 true))",
            &["unknown-symbol", "timeout"][..],
        ),
        // Nothing is left to search.
        ("(check-sat) (assert p)", &["unknown-symbol"]),
    ] {
        // On a loaded machine the check itself can start past the deadline, and
        // the script then ends without an error.
        let mut waits = (4..12).map(|i| std::time::Duration::from_millis(1 << i));
        let found = waits.find_map(|wait| codes(script, wait));
        assert_eq!(found.as_deref(), Some(expected), "{script}");
    }
}

/// The option is one mistake. With it at the top, `pop` would remove no name.
#[test]
fn a_late_option_neither_hides_nor_causes_another_mistake() {
    let late = "(set-option :global-declarations true)";
    for (script, expected) in [
        (
            format!("(push 1) (declare-const x Int) {late} (pop 1) (assert (> x 1)) (assert 7)"),
            &["late-option", "type-mismatch"][..],
        ),
        (
            format!("(declare-const x Int) (assert (> x true)) {late} (assert 8)"),
            &["type-mismatch", "late-option", "type-mismatch"],
        ),
        (
            format!("{late} (assert 7) (declare-const x Int) (assert (> x 1))"),
            &["type-mismatch"],
        ),
        // Nothing before the option starts the script.
        (format!("(set-lgic QF_UFLIA) {late}"), &["unknown-command"]),
        (format!("(set-logic) {late}"), &["command-shape"]),
        (
            format!("(set-option :global-declarations 1) {late}"),
            &["command-shape"],
        ),
        (format!("(pop 1) {late}"), &["nothing-to-pop"]),
        (format!("(reset) {late}"), &["unsupported-command"]),
    ] {
        let found = mistakes(&script);
        let codes: Vec<_> = found.iter().map(|m| m.code).collect();
        assert_eq!(codes, expected, "{script}");
    }
}

/// Either name of a label and a constant may be the one to change.
#[test]
fn a_label_with_a_taken_name_neither_hides_nor_causes_another_mistake() {
    let label = "(declare-const a Bool) (declare-const p Bool) (assert (! p :named a))";
    for (rest, expected) in [
        ("(assert 7)", &["name-taken", "type-mismatch"][..]),
        ("(assert (> a 1))", &["name-taken"]),
        ("(declare-const a Int)", &["name-taken"]),
    ] {
        let found = mistakes(&format!("{label} {rest}"));
        let codes: Vec<_> = found.iter().map(|m| m.code).collect();
        assert_eq!(codes, expected, "{rest}");
    }
}

/// Leaving the label out changes no name.
#[test]
fn a_label_on_an_expression_with_a_bound_name_is_one_mistake() {
    let label = "(assert (let ((x 1)) (! (= x 1) :named n)))";
    let function = "(define-fun g ((x Int)) Bool (! (> x 1) :named n))";
    let both = |rest: &str| [label, function].map(|first| format!("{first} {rest}"));
    let mut cases = Vec::new();
    for (rest, expected) in [
        ("", &["label-scope"][..]),
        ("(assert 7)", &["label-scope", "type-mismatch"]),
        ("(assert (> x 1))", &["label-scope", "unknown-symbol"]),
        ("(declare-const x Int) (assert (> x 1))", &["label-scope"]),
        ("(declare-const n Int) (assert (> n 1))", &["label-scope"]),
        ("(assert (! true :named n))", &["label-scope"]),
        ("(pop 1)", &["label-scope", "nothing-to-pop"]),
        (
            "(assert (let ((x 2)) (! (= x 1) :named k)))",
            &["label-scope", "label-scope"],
        ),
    ] {
        cases.extend(both(rest).map(|script| (script, expected)));
    }
    // The function may be used once it is corrected.
    cases.push((format!("{function} (assert (g 1))"), &["label-scope"]));
    cases.push((
        format!("(assert 7) {label}"),
        &["type-mismatch", "label-scope"],
    ));
    for (script, expected) in cases {
        let found = mistakes(&script);
        let codes: Vec<_> = found.iter().map(|m| m.code).collect();
        assert_eq!(codes, expected, "{script}");
    }
}

/// A name declared again in an open level is a duplicate, and may have been
/// meant for the unknown one after it.
#[test]
fn a_name_can_be_declared_again_only_once_its_level_can_be_closed() {
    for mistake in [
        "(assert 1)",
        "(set-option :global-declarations)",
        "(push 1 1)",
        "(push x)",
        "(check-sat 1)",
        "(psuh 1)",
    ] {
        for (before, after, count) in [
            ("(push 1) (declare-const lo Int)", "", 1),
            ("(push 1) (declare-const lo Int)", "(pop 1)", 2),
            ("(push 1) (declare-const lo Int)", "(push 1) (pop 1)", 1),
            ("(push 1) (declare-const lo Int)", "(push 1) (pop 2)", 2),
            ("(push 1) (declare-const lo Int) (push 1)", "(pop 1)", 1),
            ("(push 1) (declare-const lo Int) (push 1)", "(pop)", 1),
            ("(push 2) (declare-const lo Int)", "(pop 1)", 2),
            // Declared again and closed again, or not.
            (
                "(push 1) (declare-const lo Int)",
                "(pop 1) (declare-const lo Int)",
                1,
            ),
            (
                "(push 1) (declare-const lo Int)",
                "(pop 1) (push 1) (declare-const lo Int) (pop 1)",
                2,
            ),
        ] {
            let script =
                format!("{before} {mistake} {after} (declare-const lo Int) (assert (> hi 0))");
            assert_eq!(mistakes(&script).len(), count, "{script}");
        }
    }
}

#[test]
fn a_set_is_charged_for_the_slots_it_grows_to() {
    // One number more than seven eighths of 1024 slots doubles them.
    for (names, slots) in [(896, 1024), (897, 2048)] {
        let set: std::collections::HashMap<u32, bool> = (0..names).map(|i| (i, true)).collect();
        assert!(set.capacity() <= slots * 7 / 8, "{names}");
        assert!(
            super::set_bytes(names as usize) >= 5 * (slots + slots / 2),
            "{names}"
        );
    }
}

/// Each node is looked at a fixed number of times, however many names are in
/// doubt.
#[test]
fn the_work_grows_with_the_script_and_not_with_the_names_in_doubt() {
    for count in [100, 3000] {
        let mut script = String::from("(assert p)\n(psuh 1)\n");
        for i in 0..count {
            script += &format!("(declare-const c{i} T{i})\n(push 1)\n(declare-const d{i} Int)\n");
            script += &format!("(assert (> c{i} d{i}))\n(pop 1)\n(assert (> d{i} 0))\n");
        }
        let nodes = script.split([' ', '(']).filter(|w| !w.is_empty()).count() as u64
            + script.matches('(').count() as u64;
        STEPS.set(0);
        let report = session().run_script(&script).unwrap_err().report;
        // The two before the loop, and the type of each `c`.
        assert_eq!(
            report.diagnostics.len() + report.omitted as usize,
            count + 2
        );
        assert!(STEPS.get() < 8 * nodes, "{} {nodes}", STEPS.get());
    }
}
