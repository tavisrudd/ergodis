//! Session-owned symbol table and `define-fun` templates.
//!
//! Every name a script declares or defines has one current [`Meaning`],
//! indexed by a session symbol id that stays valid across `run_script` calls.
//! `push` opens a scope; a declaration records the meaning it replaced on a
//! trail, and `pop` restores the trail to the scope's mark, so declarations,
//! definitions and sorts leave scope together with the assertions made in it.
//! Under `:global-declarations` declarations are not recorded and outlive
//! `pop`.
//!
//! A `define-fun` with parameters is kept as a [`Template`]: a copy of its
//! body's nodes, with symbols translated to session ids, in a pool that does
//! not depend on the reader of the script that defined it.

use super::lower::{Sort, Value};
use super::reader::{Node, NodeKind, Reader, NONE};
use super::refusal::Refusal;
use std::collections::HashMap;

/// Most assertion levels a session holds open.
pub(super) const MAX_SCOPES: usize = 1 << 20;

/// Tag of a node id that indexes the template pool rather than the reader.
pub(super) const POOL: u32 = 1 << 31;

#[derive(Clone, Debug)]
pub(super) enum Meaning {
    Free,
    Const {
        term: u32,
        sort: Sort,
    },
    Func {
        arity: u32,
        sort: Sort,
        /// The function's slot in the session's census.
        slot: u32,
    },
    /// A parameterless `define-fun`, already lowered.
    Def(Value),
    /// A `define-fun` with parameters: index into [`Templates::macros`].
    Macro(u32),
}

#[derive(Clone, Debug)]
struct Entry {
    meaning: Meaning,
    /// The name is also a declared uninterpreted sort (a separate namespace).
    sort: bool,
}

#[derive(Clone, Copy)]
struct Scope {
    trail: usize,
    assertions: usize,
}

pub(super) struct Symbols {
    /// Session id of each spelling; identity is by bytes.
    ids: HashMap<Box<[u8]>, u32>,
    /// Spelling of each id for display, with any non-UTF-8 byte replaced.
    names: Vec<Box<str>>,
    entries: Vec<Entry>,
    /// Entries replaced since the outermost scope, as `(symbol, previous)`.
    trail: Vec<(u32, Entry)>,
    scopes: Vec<Scope>,
    global: bool,
}

impl Symbols {
    pub(super) fn new() -> Self {
        Self {
            ids: HashMap::new(),
            names: Vec::new(),
            entries: Vec::new(),
            trail: Vec::new(),
            scopes: Vec::new(),
            global: false,
        }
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
            sort: false,
        });
        id
    }

    pub(super) fn name(&self, sym: u32) -> &str {
        &self.names[sym as usize]
    }

    pub(super) fn meaning(&self, sym: u32) -> &Meaning {
        &self.entries[sym as usize].meaning
    }

    pub(super) fn is_sort(&self, sym: u32) -> bool {
        self.entries[sym as usize].sort
    }

    /// Give a free name its meaning in the current scope.
    pub(super) fn declare(&mut self, sym: u32, meaning: Meaning) -> Result<(), Refusal> {
        if !matches!(self.meaning(sym), Meaning::Free) {
            return Err(Refusal::Redeclared(self.name(sym).into()));
        }
        self.record(sym);
        self.entries[sym as usize].meaning = meaning;
        Ok(())
    }

    pub(super) fn declare_sort(&mut self, sym: u32) -> Result<(), Refusal> {
        if self.is_sort(sym) {
            return Err(Refusal::Redeclared(self.name(sym).into()));
        }
        self.record(sym);
        self.entries[sym as usize].sort = true;
        Ok(())
    }

    fn record(&mut self, sym: u32) {
        if !self.global && !self.scopes.is_empty() {
            self.trail.push((sym, self.entries[sym as usize].clone()));
        }
    }

    pub(super) fn set_global(&mut self, global: bool) {
        self.global = global;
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
            if let Some((sym, prev)) = self.trail.pop() {
                self.entries[sym as usize] = prev;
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
