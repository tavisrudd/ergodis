//! The mistakes of a script after its first.
//!
//! Once a script is refused, the commands left are checked by the code that
//! runs them, in the form that builds nothing, and the session is then put back
//! as the first mistake left it. A mistake is reported only when correcting
//! the ones before it cannot remove it. So each mistake puts names in
//! [`Doubt`], and a command that uses one of them is not judged. That can miss
//! a mistake, which the next run then finds, but never makes one up.

use super::explain::{self, commands, DECLARE, DIVISION};
use super::lower::{is_reserved, Lowering};
use super::print::{is_command, COMMANDS};
use super::reader::{NodeKind, Reader, NONE};
use super::refusal::{Refusal, Refused};
use super::symbols::{Meaning, Symbols, POOL};
use super::{After, SmtSession};
use ergodis_report::{nearest, Diagnostic, Help, Kind, Report, MAX_SHOWN};
use std::collections::{HashMap, HashSet};

/// Most names in doubt that an unknown name is compared with.
const MOST_COMPARED: usize = 4096;

/// The help of a further `div` or `mod`, whose new constants cannot have the
/// names that the first one's help gives them.
const DIVISION_AGAIN: &str = "rewrite it as above, with names other than q and r";

impl SmtSession {
    /// Add to `report`, which tells why `command` was refused, the mistakes of
    /// the commands after it, and return the last command it then shows. `low`
    /// is as the refusal left it, and can lower nothing more afterwards.
    ///
    /// A limit or a fault stays alone, since the script may have no mistake.
    #[cold]
    pub(super) fn add_later_mistakes(
        &mut self,
        rd: &Reader,
        script: &str,
        low: &mut Lowering,
        command: u32,
        error: &Refused,
        report: &mut Report,
    ) -> u32 {
        let is_mistake = |d: &Diagnostic| {
            matches!(d.kind, Kind::Input | Kind::Unsupported) && d.option.is_none()
        };
        // The copy of the names is charged to the memory budget, as the
        // formulas of a check are, with those that the rest of the script adds
        // and what `Doubt` keeps of them: three sets, and two lists that can have
        // the last half of their room beside the new one while they grow.
        let names = self.syms.count() + rd.symbol_count();
        let lists = 3 * names * std::mem::size_of::<(u32, (u64, usize))>();
        let sets = 3 * set_bytes(names);
        let copy = self.syms.bytes(rd.symbol_count(), script.len()) + sets + lists;
        if rd.node(command).next == NONE
            || !report.diagnostics.iter().all(is_mistake)
            || self.limits_after(copy as u64, false).is_err()
        {
            return command;
        }
        if self.is_late() {
            stop_counting(report);
            return command;
        }
        let (syms, templates) = (self.syms.clone(), low.template_count());
        low.find_refusable(&mut self.syms);
        let shown = self.check_rest(rd, script, low, command, error, report);
        self.syms = syms;
        low.forget_templates(templates);
        shown
    }

    fn check_rest(
        &mut self,
        rd: &Reader,
        script: &str,
        low: &mut Lowering,
        first: u32,
        error: &Refused,
        report: &mut Report,
    ) -> u32 {
        let mut doubt = Doubt::new(rd, script);
        let mut at = rd.first();
        while at != first {
            (doubt.before, at) = (at, rd.node(at).next);
        }
        let mut before = first;
        doubt.after(&mut self.syms, low, first, Some(error));
        let (mut shown, mut next) = (first, rd.node(first).next);
        while next != NONE && !doubt.ended {
            if self.is_late() {
                stop_counting(report);
                break;
            }
            let command = next;
            next = rd.node(command).next;
            doubt.before = std::mem::replace(&mut before, command);
            low.reset();
            if doubt.levels {
                // The level opened for it holds every name declared from here on.
                self.syms.set_global(false);
            }
            if !doubt.can_judge(&mut self.syms, low, command) {
                doubt.after(&mut self.syms, low, command, None);
                continue;
            }
            let checked = self.command::<true>(rd, low, &mut |_| {}, &mut |_| {}, command);
            let undecided = low.take_undecided();
            match checked {
                Ok(After::Exit) => break,
                Ok(_) => {}
                Err(e) if e.reason == Refusal::Deadline => {
                    stop_counting(report);
                    break;
                }
                Err(e) => {
                    if !undecided && doubt.is_certain(&self.syms, command, &e.reason) {
                        if report.diagnostics.len() < MAX_SHOWN {
                            let found = explain::refused(rd, script, self, low, command, &e);
                            for mut diagnostic in found.diagnostics {
                                if doubt.may_be_misspelt(&self.syms, &e.reason) {
                                    leave_out_advice(&mut diagnostic);
                                }
                                add(report, diagnostic);
                            }
                            shown = command;
                        } else {
                            report.omitted += 1;
                        }
                    }
                    doubt.after(&mut self.syms, low, command, Some(&e));
                }
            }
            if undecided {
                // It may have a mistake that comes first, from any of its names.
                doubt.put_all(&mut self.syms, low, command, |_, _| true);
            }
        }
        shown
    }
}

/// Add `diagnostic` to `report`. The names that the help for `div` and `mod`
/// declares can be declared once, so a second one refers to the first.
fn add(report: &mut Report, mut diagnostic: Diagnostic) {
    let divides = |d: &Diagnostic| {
        let help = d.help.as_ref();
        help.is_some_and(|help| help.text.starts_with(DIVISION))
    };
    if divides(&diagnostic) && report.diagnostics.iter().any(divides) {
        diagnostic = diagnostic.help(DIVISION_AGAIN);
    }
    report.diagnostics.push(diagnostic);
}

/// Say that the deadline ended the search, in place of a number of mistakes that
/// depends on the time.
fn stop_counting(report: &mut Report) {
    let message = match std::mem::take(&mut report.omitted) {
        0 => "the timeout passed before the rest of the script was searched for mistakes",
        _ => "there are more mistakes, but the timeout passed before all were counted",
    };
    let stopped = Diagnostic::new(Kind::Limit, "timeout", message);
    report.diagnostics.push(stopped);
}

/// Leave out a name that may have been meant for an unknown one, or how to
/// declare it.
fn leave_out_advice(diagnostic: &mut Diagnostic) {
    let unknown = matches!(diagnostic.code, "unknown-symbol" | "unknown-type");
    let advice = |help: &mut Help| !help.certain || help.text.starts_with(DECLARE);
    if unknown && diagnostic.help.take_if(advice).is_some() {
        diagnostic.related.clear();
    }
}

/// The most bytes that a set of up to `names` names takes, or a map from them to
/// a flag. Its slots, of an entry and a control byte, are a power of two, at most
/// seven in eight are used, and while it grows the last ones, half as many, are
/// held too.
fn set_bytes(names: usize) -> usize {
    let slots = (names.saturating_mul(8) / 7 + 4).next_power_of_two();
    (slots + slots / 2) * (std::mem::size_of::<(u32, bool)>() + 1)
}

/// Whether `name` has a meaning, from the script or the language.
fn is_known(syms: &Symbols, name: &str) -> bool {
    let declared = |sym| !matches!(syms.meaning(sym), Meaning::Free);
    syms.find(name).is_some_and(declared)
        || syms.is_type(name)
        || is_reserved(name)
        || is_command(name)
}

/// Whether `command` gives a name a meaning.
fn declares(command: &str) -> bool {
    command.starts_with("declare-") || command.starts_with("define-")
}

/// What the mistakes so far leave open, because it depends on how they are
/// corrected.
struct Doubt<'a> {
    rd: &'a Reader,
    script: &'a str,
    /// The names, by session id, that may get another meaning or none.
    names: HashSet<u32>,
    /// Those that may only have left scope, and whether the commands not judged
    /// have enough `pop`s for that. Only then can they be declared again.
    scoped: HashMap<u32, bool>,
    /// The names declared in levels that those `pop`s left open, and where each
    /// level or run of levels starts in it.
    open: Vec<u32>,
    starts: Vec<(u64, usize)>,
    /// How many of the names that the levels of the session hold are in `open`.
    listed: usize,
    /// Whether the command at hand is not judged only because it uses those.
    scope_only: bool,
    /// Whether the open levels are, and so which names `pop` removed.
    levels: bool,
    /// Whether the command at hand may have changed them, and how many of the
    /// names that a level holds are in doubt with it.
    shaken: bool,
    held: usize,
    /// Whether a declaration may have been meant for another name, which can be
    /// any that has no meaning.
    unknown: bool,
    /// Whether a declaration that was accepted may have been, so that the name
    /// it has is free.
    taken: bool,
    /// The command before the one at hand, and whether it was a stray piece,
    /// whose rest can be the one at hand.
    before: u32,
    piece: bool,
    /// Whether the script may have ended.
    ended: bool,
    /// The names that were types in some scope, and how many of the session's
    /// types they cover.
    types: (HashSet<u32>, usize),
}

impl<'a> Doubt<'a> {
    fn new(rd: &'a Reader, script: &'a str) -> Self {
        Self {
            rd,
            script,
            names: HashSet::new(),
            scoped: HashMap::new(),
            open: Vec::new(),
            starts: Vec::new(),
            listed: 0,
            scope_only: false,
            levels: false,
            shaken: false,
            held: 0,
            unknown: false,
            taken: false,
            before: NONE,
            piece: false,
            ended: false,
            types: (HashSet::new(), 0),
        }
    }

    /// The nodes from `id` to the last one inside it.
    fn inside(&self, id: u32) -> impl Iterator<Item = u32> + use<'a> {
        let (rd, end) = (self.rd, self.rd.node(id).end);
        (id..rd.node_count() as u32).take_while(move |&at| {
            #[cfg(test)]
            tests::step();
            at == id || rd.node(at).start < end
        })
    }

    /// The items of the list at node `id`.
    fn items(&self, id: u32) -> impl Iterator<Item = u32> + use<'a> {
        explain::items(self.rd, id)
    }

    fn name(&self, id: u32) -> Option<&'a str> {
        let node = self.rd.node(id);
        let symbol = self.rd.kind(id) == NodeKind::Symbol;
        symbol.then(|| &self.script[node.start as usize..node.end as usize])
    }

    /// The name that the list at node `id` starts with.
    fn head(&self, id: u32) -> Option<&'a str> {
        self.items(id).next().and_then(|head| self.name(head))
    }

    /// Whether what is found in `command` is a mistake whatever is in doubt.
    /// A stray word or a list that starts with no command, or nearly one, can
    /// be a piece of a broken command before it.
    fn can_judge(&mut self, syms: &mut Symbols, low: &mut Lowering, command: u32) -> bool {
        self.scope_only = false;
        let Some(name) = self.head(command).filter(|_| !self.piece) else {
            return false;
        };
        match name {
            "push" | "pop" => !self.levels,
            "assert" | "declare-const" | "declare-fun" | "declare-sort" | "define-fun" => {
                // The command's own name is no use of a name.
                let mut scoped = false;
                let certain = !self.inside(command).skip(2).any(|id| {
                    let sym = low.symbol(syms, id).ok();
                    scoped |= sym.is_some_and(|sym| self.scoped.contains_key(&sym));
                    sym.is_some_and(|sym| self.names.contains(&sym))
                });
                self.scope_only = certain && scoped;
                certain && !scoped
            }
            _ => is_command(name) || nearest(name, COMMANDS).is_some(),
        }
    }

    /// Whether a refusal for `reason` stays when the mistakes before it are
    /// corrected. Limits are not mistakes, and are reported alone.
    fn is_certain(&mut self, syms: &Symbols, command: u32, reason: &Refusal) -> bool {
        match reason {
            Refusal::Redeclared(name) => !(self.levels || self.taken) || is_reserved(name),
            Refusal::Undeclared(name)
            | Refusal::RecursiveDefinition(name)
            | Refusal::UnsupportedSort(name) => {
                let fixed = !self.unknown || is_reserved(name);
                fixed && !(self.levels && self.left_scope(syms, name))
            }
            // Which part is missing depends on which names are types.
            Refusal::Malformed(_) => {
                let names = self.inside(command).filter_map(|id| self.name(id));
                let free: Vec<_> = names.filter(|name| !is_known(syms, name)).collect();
                let left = |doubt: &mut Self, name| doubt.levels && doubt.left_scope(syms, name);
                !free
                    .into_iter()
                    .any(|name| self.unknown || left(self, name))
            }
            Refusal::UnsupportedCommand(_)
            | Refusal::UnsupportedLiteral
            | Refusal::UnsupportedOperator(_)
            | Refusal::Repeated(_)
            | Refusal::LabelledLocal(_)
            | Refusal::Nonlinear
            | Refusal::SortMismatch(_)
            | Refusal::Arity(_)
            | Refusal::LateGlobalDeclarations
            | Refusal::PopUnderflow => true,
            _ => false,
        }
    }

    /// Whether the unknown name that `reason` gives is like one in doubt, which
    /// may then be what was meant. With very many in doubt, one can be.
    fn may_be_misspelt(&self, syms: &Symbols, reason: &Refusal) -> bool {
        let (Refusal::Undeclared(name) | Refusal::UnsupportedSort(name)) = reason else {
            return false;
        };
        let near = |&sym: &u32| nearest(name, [syms.name(sym)]).is_some();
        let mut names = self.names.iter().chain(self.scoped.keys());
        self.names.len() + self.scoped.len() > MOST_COMPARED || names.any(near)
    }

    /// Whether `name` had a meaning or was a type that left scope.
    fn left_scope(&mut self, syms: &Symbols, name: &str) -> bool {
        let (types, seen) = &mut self.types;
        types.extend(syms.type_names(*seen));
        *seen = syms.type_count();
        let left = |sym| syms.popped(sym) || (syms.sort(sym).is_none() && types.contains(&sym));
        syms.find(name).is_some_and(left)
    }

    /// Put in doubt what depends on how `command` is corrected: it was refused
    /// for `error`, or not judged.
    fn after(
        &mut self,
        syms: &mut Symbols,
        low: &mut Lowering,
        command: u32,
        error: Option<&Refused>,
    ) {
        if self.levels {
            self.follow_levels(syms, command);
        }
        let again = self.declares_again(syms, command, error);
        let mut broken = self.commands_in(syms, low, command);
        if let Some(name) = again {
            // Another name may have been meant, or a `pop` before it is missing.
            // A built-in name is used later as if it were not declared.
            (self.shaken, self.unknown) = (true, true);
            self.names.insert(name);
        }
        if let Some(error) = error {
            broken |= self.causes(syms, low, command, error);
        }
        // It may have a mistake besides the one reported.
        let judged = error.is_some() && !self.head(command).is_some_and(declares);
        if !judged && !self.has_its_parts(command) {
            (broken, self.shaken, self.unknown) = (true, true, true);
        }
        if broken {
            // It may be other commands once its brackets or its name are
            // right, and declare any name that has no meaning. The words of
            // another command in it can declare any name again.
            let mut words = self.inside(command).skip(2);
            let joined = words.any(|id| {
                let name = self.name(id).filter(|name| is_command(name));
                let name = name.filter(|_| !self.rd.is_head(id));
                self.ended |= name == Some("exit");
                name.is_some_and(|name| !low.knows(syms, name))
            });
            if joined {
                (self.shaken, self.unknown) = (true, true);
            }
            // Any name in a misshapen declaration can be the declared one.
            let form = error.is_none_or(|e| !matches!(e.reason, Refusal::UnsupportedCommand(_)));
            let name = self.head(command).unwrap_or_default();
            let declares = form && declares(name);
            self.put_all(syms, low, command, |syms, sym| {
                let free = matches!(syms.meaning(sym), Meaning::Free);
                joined || (free && syms.sort(sym).is_none()) || (!free && declares)
            });
        }
        if std::mem::take(&mut self.shaken) {
            // Any name that an open level holds may have left scope. From the
            // first time on, a level holds every name declared.
            for name in syms.held(self.held) {
                #[cfg(test)]
                tests::step();
                self.scoped.entry(name).or_insert(false);
            }
            self.held = syms.held(0).len();
            if !std::mem::replace(&mut self.levels, true) {
                for start in syms.level_starts() {
                    self.start_levels(1, start);
                }
                self.list_open(syms);
                let _ = syms.push(1, 0);
            }
        }
    }

    /// The name that `command` declares, when that was refused because it is
    /// taken, or could have been: the command was not judged or has another
    /// mistake, or an earlier declaration of the name may have failed.
    fn declares_again(
        &self,
        syms: &mut Symbols,
        command: u32,
        error: Option<&Refused>,
    ) -> Option<u32> {
        let declared = self.items(command).nth(1).and_then(|id| self.name(id));
        let declared = declared.filter(|_| self.head(command).is_some_and(declares))?;
        let sym = syms.intern(declared.as_bytes());
        let taken = error.is_some_and(|e| matches!(e.reason, Refusal::Redeclared(_)));
        let has_meaning = match self.head(command) {
            Some("declare-sort") => syms.sort(sym).is_some(),
            _ => !matches!(syms.meaning(sym), Meaning::Free),
        };
        let still_open = match self.scoped.get(&sym) {
            Some(closed) => !closed,
            None => has_meaning,
        };
        (taken || still_open || self.names.contains(&sym)).then_some(sym)
    }

    /// Add to the names in open levels those that `syms` declared since the last
    /// call.
    fn list_open(&mut self, syms: &Symbols) {
        self.open.extend(syms.held(self.listed));
        self.listed = syms.held(0).len();
    }

    /// Open `count` levels whose names start at `start` among the open ones.
    fn start_levels(&mut self, count: u64, start: usize) {
        match self.starts.last_mut() {
            Some((levels, last)) if *last == start => *levels = levels.saturating_add(count),
            _ => self.starts.push((count, start)),
        }
    }

    /// Follow a `push` or `pop` that is not judged, as far as it has its form.
    fn follow_levels(&mut self, syms: &Symbols, command: u32) {
        let Some(name @ ("push" | "pop")) = self.head(command) else {
            return;
        };
        let mut count = match self.items(command).nth(1) {
            None => 1,
            Some(id) if self.rd.kind(id) == NodeKind::Numeral => {
                let node = self.rd.node(id);
                let digits = &self.script[node.start as usize..node.end as usize];
                digits.parse().unwrap_or(u64::MAX)
            }
            Some(_) => return,
        };
        self.list_open(syms);
        if name == "push" {
            return self.start_levels(count, self.open.len());
        }
        while count > 0 {
            // Beyond the levels known, it can close any.
            let (levels, start) = self.starts.pop().unwrap_or((count, 0));
            for name in self.open.drain(start..) {
                self.scoped.insert(name, true);
            }
            if levels > count {
                self.starts.push((levels - count, start));
            }
            count = count.saturating_sub(levels);
        }
    }

    /// Whether `command` has as many parts as it needs, and one that declares a
    /// name starts with it.
    fn has_its_parts(&self, command: u32) -> bool {
        let name = self.head(command).unwrap_or_default();
        let Some(parts) = commands::parts(name) else {
            return true;
        };
        let given = self.items(command).count() - 1;
        let fewer = matches!(name, "push" | "pop" | "set-info" | "set-option");
        let first = self.items(command).nth(1).and_then(|id| self.name(id));
        let other = |name| is_reserved(name) || is_command(name);
        (given == parts || fewer && given < parts)
            && (!declares(name) || first.is_some_and(|name| !other(name)))
    }

    /// Put in doubt what `command` and the commands inside it, which a missing
    /// bracket can put there, would do. Returns whether there are any inside,
    /// or it is itself no command.
    fn commands_in(&mut self, syms: &mut Symbols, low: &mut Lowering, command: u32) -> bool {
        let mut broken = !self.head(command).is_some_and(is_command);
        self.piece = self.head(command).is_none();
        if self.piece {
            // A stray word or list may belong to any command, most likely to
            // the one before or after it.
            (self.shaken, self.unknown) = (true, true);
            self.ended |= self.name(command) == Some("exit");
        }
        let near = |name| is_command(name) || nearest(name, COMMANDS).is_some();
        if self.before != NONE && !self.head(command).is_some_and(near) {
            self.put_all(syms, low, self.before, |_, _| true);
        }
        // The end of the last part whose names are in doubt.
        let mut covered = 0;
        for id in self.inside(command) {
            let Some(name) = self.head(id) else {
                continue;
            };
            let known = is_command(name);
            if id != command {
                // A function can have the name of a command.
                if !known || low.knows(syms, name) {
                    continue;
                }
                broken = true;
            }
            let meant = match known {
                true => name,
                false => nearest(name, COMMANDS).unwrap_or(name),
            };
            self.ended |= meant == "exit";
            self.shaken |= match meant {
                // One more level removes no name.
                "push" if known && id == command && self.levels => false,
                "push" | "pop" | "set-option" | "reset" | "reset-assertions" => true,
                _ => !known,
            };
            let declared = match name {
                "declare-datatype" | "declare-datatypes" => Some(id),
                _ if !known || declares(name) => self.items(id).nth(1),
                _ => None,
            };
            // A part inside another one is covered with it.
            let outside = |&part: &u32| self.rd.node(part).start >= covered;
            if let Some(declared) = declared.filter(outside) {
                covered = self.rd.node(declared).end;
                match low.symbol(syms, declared) {
                    Ok(sym) if self.scope_only && id == command => {
                        if self.scoped.insert(sym, false) != Some(false) {
                            self.open.push(sym);
                        }
                    }
                    _ => self.put_all(syms, low, declared, |_, _| true),
                }
            }
        }
        broken
    }

    /// Put in doubt the names that the mistake `error` in `command` may come
    /// from. Returns whether the command itself has another form than it needs.
    fn causes(
        &mut self,
        syms: &mut Symbols,
        low: &mut Lowering,
        command: u32,
        error: &Refused,
    ) -> bool {
        if error.node & POOL != 0 {
            // The body of a defined function was right where it was defined, or
            // can be used only with other arguments.
            self.names.extend(low.expanded_names());
            self.shaken = true;
            self.put_all(syms, low, command, |_, _| true);
            return false;
        }
        let list = match &error.reason {
            Refusal::Undeclared(name) | Refusal::RecursiveDefinition(name) => {
                self.shaken |= self.left_scope(syms, name);
                self.unknown |= matches!(error.reason, Refusal::RecursiveDefinition(_));
                self.taken = true;
                let sym = syms.intern(name.as_bytes());
                self.put(sym, syms);
                return false;
            }
            Refusal::UnsupportedSort(name) => {
                self.shaken |= self.left_scope(syms, name);
                self.taken = true;
                self.put_all(syms, low, error.node, |_, _| true);
                return false;
            }
            Refusal::Malformed(_) => {
                let broken = !self.in_formula(command, error.node);
                let name = self.head(command).unwrap_or_default();
                self.unknown |= broken && declares(name);
                self.shaken |= broken;
                return broken;
            }
            Refusal::UnsupportedCommand(_) => return true,
            // A label. The other declaration may be the one to change, or a
            // `pop` before this one is missing.
            Refusal::Redeclared(name) if !self.head(command).is_some_and(declares) => {
                (self.shaken, self.unknown) = (true, true);
                let sym = syms.intern(name.as_bytes());
                self.put(sym, syms);
                return false;
            }
            Refusal::PopUnderflow => {
                // The missing `push` can be anywhere before.
                for name in syms.declared_here() {
                    self.scoped.entry(name).or_insert(false);
                }
                return false;
            }
            Refusal::Arity(_) | Refusal::Nonlinear => error.node,
            Refusal::SortMismatch(_) => {
                // `assert` with a number may stand for `push` or `pop`.
                self.shaken |= self.rd.kind(error.node) == NodeKind::Numeral
                    && self.items(command).nth(1) == Some(error.node);
                self.around(command, error.node)
            }
            _ => return false,
        };
        // The declaration of any name in the expression can be the one that is
        // wrong. A parameter has its type in this command.
        let parameters: HashSet<u32> = match self.head(command) {
            Some("define-fun") => {
                let list = self.items(command).nth(2);
                let pairs = list.into_iter().flat_map(|list| self.items(list));
                let names = pairs.filter_map(|pair| self.items(pair).next());
                names.filter_map(|id| low.symbol(syms, id).ok()).collect()
            }
            _ => HashSet::new(),
        };
        let bound = self.inside(list).any(|id| {
            let sym = low.symbol(syms, id);
            sym.is_ok_and(|sym| low.local(sym).is_some() && !parameters.contains(&sym))
        });
        // A `let` name has the type of its value, elsewhere in the command.
        let list = if bound { command } else { list };
        self.put_all(syms, low, list, |syms, sym| {
            let is_type = matches!(syms.meaning(sym), Meaning::Free) && syms.sort(sym).is_some();
            !parameters.contains(&sym) && !is_type
        });
        false
    }

    /// Whether node `id` is in the formula of an `assert` or in the body of a
    /// `define-fun`, and not in another part of `command`.
    fn in_formula(&self, command: u32, id: u32) -> bool {
        let formula = match self.head(command) {
            Some("assert") => self.items(command).nth(1),
            Some("define-fun") => self.items(command).nth(4),
            _ => None,
        };
        let holds =
            |formula: u32| id >= formula && self.rd.node(id).start < self.rd.node(formula).end;
        formula.is_some_and(holds)
    }

    /// The innermost list of `command` that holds node `id`.
    fn around(&self, command: u32, id: u32) -> u32 {
        let start = self.rd.node(id).start;
        let holds =
            |&list: &u32| self.rd.kind(list) == NodeKind::List && self.rd.node(list).end > start;
        (command..id).rev().find(holds).unwrap_or(command)
    }

    /// Put the name `sym` in doubt, unless the language gives it its meaning.
    fn put(&mut self, sym: u32, syms: &Symbols) {
        let name = syms.name(sym);
        if !is_reserved(name) && !matches!(name, "forall" | "exists" | "as" | "_") {
            self.names.insert(sym);
        }
    }

    /// Put in doubt the names in the part at node `id` that `may` be.
    fn put_all(
        &mut self,
        syms: &mut Symbols,
        low: &mut Lowering,
        id: u32,
        may: impl Fn(&Symbols, u32) -> bool,
    ) {
        for id in self.inside(id) {
            if let Ok(sym) = low.symbol(syms, id) {
                if may(syms, sym) {
                    self.put(sym, syms);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
