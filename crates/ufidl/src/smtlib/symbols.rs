//! Session-owned symbol table and `define-fun` templates.
//!
//! Every name a script declares or defines has one current [`Meaning`],
//! indexed by a session symbol id that stays valid across `run_script` calls.
//! `push` opens a scope; a declaration records the meaning it replaced on a
//! trail, and `pop` restores the trail to the scope's mark, so declarations,
//! definitions and sorts leave scope together with the assertions made in it.
//! Under `:global-declarations` declarations are not recorded and outlive
//! `pop`. The option holds for a whole session: were it switched in between, a
//! definition could outlive a name that it uses, and take the meaning of a
//! later declaration of that name.
//!
//! A `define-fun` with parameters is kept as a [`Template`]: a copy of its
//! body's nodes, with symbols translated to session ids, in a pool that does
//! not depend on the reader of the script that defined it.

use super::lower::{Sort, Value};
use super::print::Symbol;
use super::reader::{Node, NodeKind, Reader, NONE};
use super::refusal::Refusal;
use std::collections::HashMap;

/// Most assertion levels a session holds open.
pub(super) const MAX_SCOPES: usize = 1 << 20;

/// Tag of a node id that indexes the template pool rather than the reader.
pub(super) const POOL: u32 = 1 << 31;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Meaning {
    Free,
    Const {
        term: u32,
        sort: Sort,
    },
    Func {
        /// The argument sorts, as [`Symbols::signature`] reads them.
        signature: u32,
        sort: Sort,
        /// The function's slot in the session's census.
        slot: u32,
    },
    /// A parameterless `define-fun`, already lowered.
    Def(Value),
    /// A `define-fun` with parameters: index into [`Templates::macros`].
    Macro(u32),
    /// The `:named` label of a formula. Only its name is kept, which nothing
    /// else can then have; a formula cannot use it.
    Label,
}

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    meaning: Meaning,
    /// The uninterpreted sort the name also declares (a separate namespace).
    sort: Option<u32>,
}

/// What a declaration replaced. A name's meaning and its sort can be declared
/// in different scopes, so they come and go apart.
#[derive(Clone, Debug, PartialEq)]
enum Replaced {
    Meaning(Meaning),
    Sort(Option<u32>),
}

/// Where a name's latest declaration starts.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Declared {
    script: u32,
    offset: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Scope {
    trail: usize,
    assertions: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Symbols {
    /// Session id of each spelling; identity is by bytes.
    ids: HashMap<Box<[u8]>, u32>,
    /// Spelling of each id for display, with any non-UTF-8 byte replaced.
    names: Vec<Box<str>>,
    entries: Vec<Entry>,
    /// The latest declaration of each id that has had one.
    declared: Vec<Option<Declared>>,
    /// The name of each uninterpreted sort, and where it is declared. A sort declared again after
    /// `pop` is another sort with the same name, so neither this nor
    /// `signatures` ever shrinks.
    sorts: Vec<(u32, Declared)>,
    /// Argument sorts of each declared function.
    signatures: Vec<Box<[Sort]>>,
    /// What was replaced since the outermost scope, with its symbol.
    trail: Vec<(u32, Replaced)>,
    scopes: Vec<Scope>,
    global: bool,
    /// Whether anything has been declared, defined, asserted or pushed.
    started: bool,
    /// The number of scripts begun, so an offset is given only to the script
    /// it belongs to.
    script: u32,
}

impl Symbols {
    pub(super) fn new() -> Self {
        Self {
            ids: HashMap::new(),
            names: Vec::new(),
            entries: Vec::new(),
            declared: Vec::new(),
            sorts: Vec::new(),
            signatures: Vec::new(),
            trail: Vec::new(),
            scopes: Vec::new(),
            global: false,
            started: false,
            script: 0,
        }
    }

    /// Offsets from now on are positions in another script.
    pub(super) fn begin_script(&mut self) {
        self.script = self.script.wrapping_add(1);
    }

    /// The session id of the spelling `name`, adding it if new.
    pub(super) fn intern(&mut self, name: &[u8]) -> u32 {
        if let Some(&id) = self.ids.get(name) {
            return id;
        }
        let id = self.names.len() as u32;
        self.names.push(String::from_utf8_lossy(name).into());
        self.ids.insert(name.into(), id);
        self.entries.push(Entry {
            meaning: Meaning::Free,
            sort: None,
        });
        self.declared.push(None);
        id
    }

    /// The session id of the spelling `name`, if it has one.
    pub(super) fn find(&self, name: &str) -> Option<u32> {
        self.ids.get(name.as_bytes()).copied()
    }

    pub(super) fn name(&self, sym: u32) -> &str {
        &self.names[sym as usize]
    }

    pub(super) fn meaning(&self, sym: u32) -> &Meaning {
        &self.entries[sym as usize].meaning
    }

    /// The uninterpreted sort named `sym` in scope.
    pub(super) fn sort(&self, sym: u32) -> Option<Sort> {
        self.entries[sym as usize].sort.map(Sort::Declared)
    }

    /// Whether `name` is a type here: Int, Bool or a declared one in scope.
    pub(super) fn is_type(&self, name: &str) -> bool {
        let declared = |sym| self.sort(sym).is_some();
        matches!(name, "Int" | "Bool") || self.find(name).is_some_and(declared)
    }

    /// Whether a constant or function of this name left scope and none has
    /// replaced it. Only [`Symbols::pop`] frees a name that was declared.
    pub(super) fn popped(&self, sym: u32) -> bool {
        matches!(self.meaning(sym), Meaning::Free) && self.declared[sym as usize].is_some()
    }

    /// The names whose meaning is one that `fits`.
    pub(super) fn named(&self, fits: impl Fn(&Meaning) -> bool) -> impl Iterator<Item = &str> {
        let named = self.entries.iter().zip(&self.names);
        named.filter_map(move |(entry, name)| fits(&entry.meaning).then_some(&**name))
    }

    /// The names of the declared types in scope.
    pub(super) fn declared_types(&self) -> impl Iterator<Item = &str> {
        let named = self.entries.iter().zip(&self.names);
        named.filter_map(|(entry, name)| entry.sort.map(|_| &**name))
    }

    /// The number of types declared so far, in scope or not.
    pub(super) fn type_count(&self) -> usize {
        self.sorts.len()
    }

    /// The names of the types declared after the first `count`.
    pub(super) fn type_names(&self, count: usize) -> impl Iterator<Item = u32> + '_ {
        self.sorts[count..].iter().map(|&(name, _)| name)
    }

    /// The names whose declarations the open levels hold, from the one at `from`
    /// on.
    pub(super) fn held(&self, from: usize) -> impl ExactSizeIterator<Item = u32> + '_ {
        self.trail[from..].iter().map(|&(name, _)| name)
    }

    /// Where the names of each open level start among those of [`Symbols::held`].
    pub(super) fn level_starts(&self) -> impl Iterator<Item = usize> + '_ {
        self.scopes.iter().map(|scope| scope.trail)
    }

    /// The names of constants and functions that the current script declared.
    pub(super) fn declared_here(&self) -> impl Iterator<Item = u32> + '_ {
        (0..self.names.len() as u32).filter(|&sym| self.declared_at(sym).is_some())
    }

    /// The number of names met so far.
    pub(super) fn count(&self) -> usize {
        self.names.len()
    }

    /// Estimated bytes of a copy of this table that gains `more` names of
    /// `length` bytes together.
    pub(super) fn bytes(&self, more: usize, length: usize) -> usize {
        use std::mem::size_of;
        // Each spelling is held twice. The map keeps one slot in eight free, and
        // up to half after it has grown.
        let names: usize = self.names.iter().map(|name| 2 * name.len()).sum();
        let name = 2 * size_of::<(Box<[u8]>, u32)>()
            + size_of::<Box<str>>()
            + size_of::<Entry>()
            + size_of::<Option<Declared>>();
        let signatures: usize = self.signatures.iter().map(|s| size_of_val(&**s)).sum();
        names
            + 2 * length
            + (self.names.len() + more) * name
            + self.sorts.len() * size_of::<(u32, Declared)>()
            + self.signatures.len() * size_of::<Box<[Sort]>>()
            + signatures
            + self.trail.len() * size_of::<(u32, Replaced)>()
            + self.scopes.len() * size_of::<Scope>()
    }

    /// `sort` as SMT-LIB 2 writes it.
    pub(super) fn sort_name(&self, sort: Sort) -> Symbol<'_> {
        Symbol(match sort {
            Sort::Int => "Int",
            Sort::Bool => "Bool",
            Sort::Declared(s) => self.name(self.sorts[s as usize].0),
        })
    }

    /// Keep the argument sorts of a function and return their index.
    pub(super) fn add_signature(&mut self, args: Vec<Sort>) -> u32 {
        self.signatures.push(args.into());
        self.signatures.len() as u32 - 1
    }

    pub(super) fn signature(&self, signature: u32) -> &[Sort] {
        &self.signatures[signature as usize]
    }

    /// Where the name's declaration starts, when the current script holds it.
    pub(super) fn declared_at(&self, sym: u32) -> Option<u32> {
        self.here(self.declared[sym as usize]?)
    }

    /// The same for the type of that name in scope.
    pub(super) fn type_declared_at(&self, sym: u32) -> Option<u32> {
        let sort = self.entries[sym as usize].sort?;
        self.here(self.sorts[sort as usize].1)
    }

    fn here(&self, declared: Declared) -> Option<u32> {
        (declared.script == self.script).then_some(declared.offset)
    }

    /// Give a free name its meaning in the current scope; `offset` is where
    /// the current script declares it.
    pub(super) fn declare(
        &mut self,
        sym: u32,
        meaning: Meaning,
        offset: u32,
    ) -> Result<(), Refusal> {
        if !matches!(self.meaning(sym), Meaning::Free) {
            return Err(Refusal::Redeclared(self.name(sym).into()));
        }
        let replaced = std::mem::replace(&mut self.entries[sym as usize].meaning, meaning);
        self.record(sym, Replaced::Meaning(replaced));
        self.start();
        self.declared[sym as usize] = Some(Declared {
            script: self.script,
            offset,
        });
        Ok(())
    }

    /// Give a name that is no type here a sort of its own, as
    /// [`Symbols::declare`] gives a free name its meaning.
    pub(super) fn declare_sort(&mut self, sym: u32, offset: u32) -> Result<(), Refusal> {
        if self.sort(sym).is_some() {
            return Err(Refusal::Redeclared(self.name(sym).into()));
        }
        let sort = Some(self.sorts.len() as u32);
        let replaced = std::mem::replace(&mut self.entries[sym as usize].sort, sort);
        self.record(sym, Replaced::Sort(replaced));
        self.start();
        let script = self.script;
        self.sorts.push((sym, Declared { script, offset }));
        Ok(())
    }

    fn record(&mut self, sym: u32, replaced: Replaced) {
        if !self.global && !self.scopes.is_empty() {
            self.trail.push((sym, replaced));
        }
    }

    pub(super) fn set_global(&mut self, global: bool) {
        self.global = global;
    }

    /// Note that something was declared, defined, asserted or pushed.
    pub(super) fn start(&mut self) {
        self.started = true;
    }

    pub(super) fn has_started(&self) -> bool {
        self.started
    }

    /// The number of open scopes.
    pub(super) fn levels(&self) -> usize {
        self.scopes.len()
    }

    /// Open `count` scopes whose assertions start at index `assertions`.
    pub(super) fn push(&mut self, count: u64, assertions: usize) -> Result<(), Refusal> {
        if count > (MAX_SCOPES - self.scopes.len()) as u64 {
            return Err(Refusal::ScopeCapacity);
        }
        for _ in 0..count {
            self.scopes.push(Scope {
                trail: self.trail.len(),
                assertions,
            });
        }
        Ok(())
    }

    /// Close the `count` innermost scopes, restoring the meanings they
    /// replaced, and return the assertion count to keep and whether any
    /// symbols were restored.
    pub(super) fn pop(&mut self, count: u64) -> Result<(usize, bool), Refusal> {
        if count > self.scopes.len() as u64 {
            return Err(Refusal::PopUnderflow);
        }
        let keep = self.scopes.len() - count as usize;
        let Some(&scope) = self.scopes.get(keep) else {
            return Ok((usize::MAX, false));
        };
        self.scopes.truncate(keep);
        let restored = self.trail.len() > scope.trail;
        while self.trail.len() > scope.trail {
            if let Some((sym, replaced)) = self.trail.pop() {
                let entry = &mut self.entries[sym as usize];
                match replaced {
                    Replaced::Meaning(meaning) => entry.meaning = meaning,
                    Replaced::Sort(sort) => entry.sort = sort,
                }
            }
        }
        Ok((scope.assertions, restored))
    }

    /// Declared constants in scope as `(name, term, sort)`, sorted by name.
    pub(super) fn constants(&self) -> Vec<(&str, u32, Sort)> {
        let mut out: Vec<_> = self
            .entries
            .iter()
            .zip(&self.names)
            .filter_map(|(e, n)| match e.meaning {
                Meaning::Const { term, sort } => Some((&**n, term, sort)),
                _ => None,
            })
            .collect();
        out.sort_unstable_by(|a, b| a.0.cmp(b.0));
        out
    }
}

/// A `define-fun` with parameters.
pub(super) struct Template {
    /// Symbol the template was defined under.
    pub(super) name: u32,
    /// Parameter symbols and sorts.
    pub(super) params: Vec<(u32, Sort)>,
    /// Declared result sort, checked against the lowered body.
    pub(super) sort: Sort,
    /// Root of the body, tagged with [`POOL`].
    pub(super) body: u32,
}

/// Bodies of every template, as reader nodes whose `next` and list `data`
/// ids are tagged with [`POOL`] and whose symbol `data` is a session id.
#[derive(Default)]
pub(super) struct Templates {
    pub(super) nodes: Vec<Node>,
    pub(super) kinds: Vec<NodeKind>,
    /// Source bytes of the copied bodies; node spans index this buffer.
    pub(super) src: Vec<u8>,
    pub(super) macros: Vec<Template>,
}

impl Templates {
    pub(super) fn node(&self, id: u32) -> Node {
        self.nodes[(id & !POOL) as usize]
    }

    pub(super) fn kind(&self, id: u32) -> NodeKind {
        self.kinds[(id & !POOL) as usize]
    }

    /// Append the reader subtree at `root`, translating each symbol node's
    /// data with `sym`, and return the tagged root. A subtree is the
    /// contiguous run of pre-order nodes that start inside the root's span.
    ///
    /// Node `root + i` becomes node `i` of the copy, and none is left out.
    /// `explain::refused` finds a part of a body in the script by that
    /// distance, and the test
    /// `each_node_of_a_body_is_found_where_the_script_has_it` holds it.
    pub(super) fn copy(
        &mut self,
        rd: &Reader,
        src: &[u8],
        root: u32,
        mut sym: impl FnMut(u32) -> u32,
    ) -> u32 {
        let first = rd.node(root);
        let base = self.nodes.len() as u32;
        let shift = self.src.len() as u32;
        self.src
            .extend_from_slice(&src[first.start as usize..first.end as usize]);
        let retag = |id: u32| {
            if id == NONE {
                NONE
            } else {
                (id - root + base) | POOL
            }
        };
        let mut id = root;
        while (id as usize) < rd.node_count() && (id == root || rd.node(id).start < first.end) {
            let (n, kind) = (rd.node(id), rd.kind(id));
            let data = match kind {
                NodeKind::List => retag(n.data),
                NodeKind::Symbol | NodeKind::Keyword => sym(n.data),
                _ => n.data,
            };
            self.nodes.push(Node {
                start: n.start - first.start + shift,
                end: n.end - first.start + shift,
                next: if id == root { NONE } else { retag(n.next) },
                data,
            });
            self.kinds.push(kind);
            id += 1;
        }
        base | POOL
    }
}
