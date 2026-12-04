//! Semantic admission: name binding and arity over the parse output.
//!
//! This stage is a separate measured boundary after parsing, never a zero-cost
//! stub. It walks the compact node pool the parser produced — not the source
//! text, which it reads only to compare name spellings — and answers two
//! questions:
//!
//! 1. **Binding.** Every name reference resolves to a binder in scope, a
//!    definition or module in this source, a declared builtin from the
//!    [`BUILTINS`] allowlist, or an external base relation. A spelling that is
//!    a binder *somewhere in the definition being checked* but is not in scope
//!    at the use is `ErrorCode::UnboundName`, which is the escaped-variable
//!    class this check exists for.
//! 2. **Arity.** A relation applied with `(…)` must agree with the argument
//!    count its definition declares, or — for an external base relation, which
//!    no definition in this source fixes — with the count of the first
//!    application that fixed it. Square-bracket application is partial
//!    application and specialization in Rel, so it is admitted explicitly and
//!    fixes nothing.
//!
//! 3. **Modules.** A definition is owned by its innermost enclosing `module`,
//!    a bare name resolves to the innermost owner on the body's module chain
//!    that declares it, module parameters are bound in every body the module
//!    owns, and `M:x` with a module base is a member lookup: a member no
//!    clause declares is `ErrorCode::UnknownMember`. Base relations and
//!    builtins are global. Qualification of anything that is not a module is
//!    symbol-keyed access and is admitted without resolving the member.
//!
//! What this stage deliberately does **not** do is recorded in the coverage
//! manifest under the `semantic` family: no types, no lowering, no execution,
//! no annotation vocabulary, and no stratification or recursion admission. A
//! form it does not understand is rejected as `ErrorCode::UnsupportedSemantics`
//! rather than admitted silently.
//!
//! Allocation: every pool is reserved by `Workspace::new`. The stage pushes
//! into fixed capacity and returns a bounded failure when it runs out.

use super::{ErrorCode, Kind, Node, NodeKind, SemanticFailure, Workspace, NONE};

/// A name the admission stage knows about: where it is spelled, where its
/// arity was fixed, and what it is. Plain data, 16 bytes, four to a cache line.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Symbol {
    /// The spelling's byte span in the source.
    pub start: u32,
    pub end: u32,
    /// Byte offset of the site that fixed this symbol's arity — a definition
    /// header or the first application of a base relation — or [`NONE`].
    pub site: u32,
    /// Filter ahead of the exact spelling comparison.
    pub hash: u16,
    /// Declared or observed argument count, meaningful when `S_FIXED` is set.
    pub arity: u8,
    pub flags: u8,
}

const _: () = assert!(std::mem::size_of::<Symbol>() == 16 && std::mem::align_of::<Symbol>() == 4);

/// A `def` in this source.
pub const S_DEF: u8 = 1;
/// A free name: not defined here, treated as an external base relation whose
/// arity the first application fixes.
pub const S_BASE: u8 = 2;
/// A variable bound by a definition parameter or an abstraction.
pub const S_BINDER: u8 = 4;
/// A name from the [`BUILTINS`] allowlist.
pub const S_BUILTIN: u8 = 8;
/// A `module` in this source.
pub const S_MODULE: u8 = 16;
/// Declares or was first used with a vararg (`x...`) parameter.
const S_VARARG: u8 = 32;
/// `arity` is meaningful.
const S_FIXED: u8 = 64;
/// A binder whose scope has closed. It stays in the definition's binder pool so
/// that a later use of the same spelling is reported as an escaped variable
/// rather than silently admitted as a base relation.
const S_STALE: u8 = 128;

/// The relation names this prototype admits without a definition in the source
/// and without treating them as base relations. This is an explicit, committed
/// allowlist of a Rel standard-library subset, not the Rel standard library:
/// the coverage manifest names it as partial. None of them fixes an arity,
/// because the aggregations and constructors here are higher-order or variadic.
#[rustfmt::skip]
pub const BUILTINS: [&str; 32] = [
    "sum", "count", "min", "max", "average", "argmin", "argmax", "first", "last", "top", "bottom",
    "sort", "reverse", "enumerate", "concat", "range", "abs", "floor", "ceiling", "sqrt", "exp",
    "log", "product", "equal", "Int", "Float", "String", "Char", "Bool", "Number", "Missing",
    "Entity",
];

/// What one admission saw. A witness for the measurement driver and a summary
/// for callers; it carries no authority to execute anything.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Admission {
    pub definitions: u32,
    pub modules: u32,
    pub base_relations: u32,
    pub binders: u32,
    pub references: u32,
    pub applications: u32,
}

/// One entry of the explicit traversal stack: a node to visit, or — when
/// `node` is [`NONE`] — a binder-scope close whose `mark` is the binder count
/// to reopen at.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(super) struct Visit {
    node: u32,
    mark: u32,
}

const _: () = assert!(std::mem::size_of::<Visit>() == 8 && std::mem::align_of::<Visit>() == 4);

impl Visit {
    /// A value with no meaning, for `Workspace::touch`'s page-fault writes.
    pub(super) const fn placeholder() -> Self {
        Self {
            node: NONE,
            mark: NONE,
        }
    }
}

/// Who declared a symbol. Parallel to the symbol pool and read only after a
/// spelling match, so the probe loop's record stays 16 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Owner {
    /// Node id of the module that owns the symbol, or [`TOP`] for the top
    /// level. Base relations and builtins are global and carry [`TOP`]. The
    /// [`SHADOWED`] bit is set on it when the spelling is declared by more
    /// than one owner.
    pub module: u32,
    /// For a module symbol, its own node id, which is what its members are
    /// owned by; [`NONE`] for every other symbol.
    pub node: u32,
}

const _: () = assert!(std::mem::size_of::<Owner>() == 8 && std::mem::align_of::<Owner>() == 4);

/// Set on `Owner::module` of every symbol whose spelling is declared by more
/// than one owner, so that a probe meeting any of them takes the level-aware
/// scan. Node ids never reach this bit, and the top-level owner is [`TOP`]
/// rather than [`NONE`] precisely so that it does not carry it.
const SHADOWED: u32 = 1 << 31;
/// The owner of a top-level item, a base relation or a builtin: the largest
/// value below the [`SHADOWED`] bit, which no node id reaches.
pub const TOP: u32 = SHADOWED - 1;

impl Owner {
    #[cfg(feature = "measurement")]
    pub(super) const fn placeholder() -> Self {
        Self::GLOBAL
    }
    const GLOBAL: Self = Self {
        module: TOP,
        node: NONE,
    };
}

/// Slots in the open-addressed symbol index for a symbol bound. Twice the
/// bound, rounded up to a power of two, so a probe always meets an empty slot.
pub(super) fn index_slots(symbols: u32) -> usize {
    ((symbols as usize).saturating_mul(2))
        .next_power_of_two()
        .max(16)
}

#[inline]
fn hash_of(source: &[u8], start: u32, end: u32) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    let mut i = start as usize;
    while i < end as usize {
        h = (h ^ u32::from(source[i])).wrapping_mul(0x0100_0193);
        i += 1;
    }
    h
}

/// Exact spelling equality, written as an explicit byte loop over two spans of
/// the one source rather than a slice comparison, whose run-time length lowers
/// to an out-of-line `memcmp` (the lesson of `performance-v1-punct-7b8b873`).
#[inline]
fn same(source: &[u8], a: (u32, u32), b: (u32, u32)) -> bool {
    if a.1 - a.0 != b.1 - b.0 {
        return false;
    }
    let mut i = 0;
    while a.0 + i < a.1 {
        if source[(a.0 + i) as usize] != source[(b.0 + i) as usize] {
            return false;
        }
        i += 1;
    }
    true
}

/// Longest spelling [`BUILTIN_LENGTHS`] can represent. One unsigned compare
/// rejects every name outside `1..=BUILTIN_MAX_LEN`, which on the Unicode
/// cohort is 903 of the 905 names seen for the first time.
const BUILTIN_MAX_LEN: usize = 15;

/// For each possible first byte, the lengths of the [`BUILTINS`] entries that
/// begin with it, one bit per length. Derived from `BUILTINS` at compile time,
/// never hand-maintained: adding an entry updates the gate, and an entry longer
/// than [`BUILTIN_MAX_LEN`] fails the build rather than escaping the gate.
const BUILTIN_LENGTHS: [u16; 256] = {
    let mut table = [0u16; 256];
    let mut i = 0;
    while i < BUILTINS.len() {
        let spelling = BUILTINS[i].as_bytes();
        assert!(!spelling.is_empty() && spelling.len() <= BUILTIN_MAX_LEN);
        table[spelling[0] as usize] |= 1u16 << spelling.len();
        i += 1;
    }
    table
};

/// [`BUILTINS`] indices ordered by first byte and then by length, so the
/// entries sharing a first byte are contiguous and [`BUILTIN_RANGE`] can name
/// them as one half-open range.
const BUILTIN_ORDER: [u8; BUILTINS.len()] = {
    let mut order = [0u8; BUILTINS.len()];
    let mut i = 0;
    while i < BUILTINS.len() {
        order[i] = i as u8;
        i += 1;
    }
    let mut i = 1;
    while i < BUILTINS.len() {
        let mut j = i;
        while j > 0 {
            let left = BUILTINS[order[j - 1] as usize].as_bytes();
            let right = BUILTINS[order[j] as usize].as_bytes();
            if left[0] > right[0] || (left[0] == right[0] && left.len() > right.len()) {
                let swap = order[j - 1];
                order[j - 1] = order[j];
                order[j] = swap;
                j -= 1;
            } else {
                break;
            }
        }
        i += 1;
    }
    order
};

/// The half-open range of [`BUILTIN_ORDER`] holding the entries whose first
/// byte is this one. Empty for every byte no builtin begins with.
const BUILTIN_RANGE: [(u8, u8); 256] = {
    let mut table = [(0u8, 0u8); 256];
    let mut i = 0;
    while i < BUILTINS.len() {
        let first = BUILTINS[BUILTIN_ORDER[i] as usize].as_bytes()[0] as usize;
        if table[first].0 == table[first].1 {
            table[first] = (i as u8, i as u8 + 1);
        } else {
            table[first].1 = i as u8 + 1;
        }
        i += 1;
    }
    table
};

/// Whether a spelling is in the [`BUILTINS`] allowlist.
///
/// The gate is exact, not a filter with a fallback: an entry is compared only
/// when its first byte and length both match, and the entries sharing a first
/// byte are contiguous in [`BUILTIN_ORDER`], so every entry the linear walk
/// would have compared is still compared and no other. The comparison starts at
/// the second byte because the range's first byte matched by construction. The
/// walk this replaces ran all 32 entries for every name that is not a builtin,
/// which is 903 of the ASCII cohort's 905 first sights.
#[inline]
fn is_builtin(source: &[u8], start: u32, end: u32) -> bool {
    let length = (end - start) as usize;
    // One unsigned compare for "empty, or longer than any builtin".
    if length.wrapping_sub(1) >= BUILTIN_MAX_LEN {
        return false;
    }
    let first = source[start as usize];
    if BUILTIN_LENGTHS[first as usize] & (1u16 << length) == 0 {
        return false;
    }
    let (low, high) = BUILTIN_RANGE[first as usize];
    let mut i = low as usize;
    while i < high as usize {
        let candidate = BUILTINS[BUILTIN_ORDER[i] as usize].as_bytes();
        if candidate.len() == length {
            let mut j = 1;
            while j < length && candidate[j] == source[start as usize + j] {
                j += 1;
            }
            if j == length {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Whether a symbol admits an application with this shape.
#[inline]
fn compatible(symbol: Symbol, applied: bool, count: u8, spread: bool) -> bool {
    if !applied || symbol.flags & S_FIXED == 0 {
        // A bare reference constrains nothing, and neither does a symbol whose
        // arity no definition or application has fixed.
        return true;
    }
    if symbol.flags & S_VARARG != 0 {
        return spread || count >= symbol.arity;
    }
    if spread {
        // `f(t..., x)` supplies at least `count - 1` values.
        return count.saturating_sub(1) <= symbol.arity;
    }
    count == symbol.arity
}

struct Walk<'a> {
    source: &'a [u8],
    out: Admission,
}

/// Admits the parse output in `w`, or reports the first failure in source
/// order. The node pool must hold a successful parse of `source`.
pub(super) fn admit(w: &mut Workspace, source: &[u8]) -> Result<Admission, SemanticFailure> {
    w.symbols.clear();
    w.owners.clear();
    w.scope.clear();
    w.definitions.clear();
    w.module_nodes.clear();
    w.binders.clear();
    // The index must start empty. The first admission on a workspace sizes it
    // inside its reserved capacity; every later one rewrites the same slots.
    // This is the stage's one bulk memory operation and it is outside the node
    // loop; it is proportional to `Limits::symbols`, not to the source.
    let slots = index_slots(w.limits.symbols);
    if w.index.len() == slots {
        for slot in w.index.iter_mut() {
            *slot = 0;
        }
    } else {
        w.index.clear();
        w.index.resize(slots, 0);
    }
    // The traversal stack is a slice of exactly `Limits::depth` entries, sized
    // on the first admission inside its reserved capacity and never resized
    // again. Its length is the depth limit; the cursor into it is a value the
    // traversal keeps, so it never needs clearing.
    let depth = w.limits.depth as usize;
    if w.visits.len() != depth {
        w.visits.clear();
        w.visits.resize(depth, Visit::placeholder());
    }
    let mut walk = Walk {
        source,
        out: Admission::default(),
    };

    // The node pool and the traversal stack leave the workspace for the scan
    // and the body checks, so that both read the nodes through a local slice
    // while `declare` and `reference` still take the workspace to bind names
    // in. Each move is three words and allocates nothing; the empty vectors
    // left behind own no storage. Both are moved back before the result, on
    // every path.
    let pool = std::mem::take(&mut w.nodes);
    let mut stack = std::mem::take(&mut w.visits);
    let result = check(w, &mut walk, &pool, &mut stack);
    w.nodes = pool;
    w.visits = stack;
    result?;
    Ok(walk.out)
}

/// Declares every definition and module, then walks every body.
fn check(
    w: &mut Workspace,
    walk: &mut Walk,
    nodes: &[Node],
    stack: &mut [Visit],
) -> Result<(), SemanticFailure> {
    // The one scan of the node pool: every definition and module this source
    // declares, so that a body may reference a definition that appears later,
    // and so that a recursive definition resolves to itself. Every definition's
    // and every module's node id is recorded here, in ascending id and so in
    // source order, because the body checks below — and the lowering's own
    // module pass — would otherwise scan the whole pool again to find the same
    // nodes. Neither pool can overflow: `declare` has already taken a symbol
    // slot for the node and fails with `SymbolCapacity` when there is none, and
    // both pools are reserved to the same bound.
    for (id, node) in nodes.iter().enumerate() {
        match node.kind {
            NodeKind::Definition => {
                declare(w, walk, nodes, id as u32, true)?;
                w.definitions.push(id as u32);
            }
            NodeKind::Module => {
                declare(w, walk, nodes, id as u32, false)?;
                w.module_nodes.push(id as u32);
            }
            _ => {}
        }
    }
    check_bodies(w, walk, nodes, stack)
}

/// Walks the body of every definition, in source order, so that the first
/// failure is the first in source order.
fn check_bodies(
    w: &mut Workspace,
    walk: &mut Walk,
    nodes: &[Node],
    stack: &mut [Visit],
) -> Result<(), SemanticFailure> {
    let bodies = w.definitions.len();
    for position in 0..bodies {
        check_definition(w, walk, nodes, stack, w.definitions[position])?;
    }
    // A source that is one bare expression declares nothing; its root is the
    // last node the parser wrote. Checking it keeps every accepted source
    // covered rather than trivially admitted.
    if bodies == 0 && !nodes.is_empty() && walk.out.modules == 0 {
        w.binders.clear();
        w.scope.clear();
        w.scope.push(TOP);
        let len = push(stack, 0, nodes, (nodes.len() - 1) as u32)?;
        run(w, walk, nodes, stack, len)?;
    }
    Ok(())
}

/// Records one definition or module header in the symbol table.
fn declare(
    w: &mut Workspace,
    walk: &mut Walk,
    nodes: &[Node],
    id: u32,
    definition: bool,
) -> Result<(), SemanticFailure> {
    let item = nodes[id as usize];
    let mut current = item.a;
    let mut arity: Option<(u8, bool)> = None;
    let name = loop {
        let n = nodes[current as usize];
        match n.kind {
            // The outermost `(…)` list declares the value arity; `[…]` is
            // specialization and declares none.
            NodeKind::Apply => {
                if arity.is_none() {
                    let (count, spread) = count_arguments(nodes, n.b);
                    let count = u8::try_from(count).map_err(|_| {
                        SemanticFailure::at(ErrorCode::ArityCapacity, n.start, n.end, NONE)
                    })?;
                    arity = Some((count, spread));
                }
                current = n.a;
            }
            NodeKind::PartialApply | NodeKind::Qualified => current = n.a,
            NodeKind::Atom if n.operator == Kind::Name => break n,
            // `def ^Person(x) = …`: the caret is part of the spelling, so the
            // symbol this declares is `^Person` and a bare `Person` is a
            // different name.
            NodeKind::Entity => break n,
            _ => {
                return Err(SemanticFailure::at(
                    ErrorCode::UnsupportedSemantics,
                    n.start,
                    n.end,
                    NONE,
                ))
            }
        }
    };
    let mut flags = if definition { S_DEF } else { S_MODULE };
    let mut count = 0;
    if let Some((declared, vararg)) = arity {
        flags |= S_FIXED;
        // A `t...` parameter is itself not a value, and it may stand for none,
        // so the fixed part of the arity excludes it.
        count = declared.saturating_sub(u8::from(vararg));
        if vararg {
            flags |= S_VARARG;
        }
    }
    if definition {
        walk.out.definitions += 1;
    } else {
        walk.out.modules += 1;
    }
    insert(
        w,
        walk.source,
        hash_of(walk.source, name.start, name.end),
        Symbol {
            start: name.start,
            end: name.end,
            site: item.start,
            hash: 0,
            arity: count,
            flags,
        },
        Owner {
            module: if item.parent == NONE {
                TOP
            } else {
                item.parent
            },
            node: if definition { NONE } else { id },
        },
    )?;
    Ok(())
}

/// Builds the owning-module chain of one body, innermost first and ending in
/// [`NONE`], and binds the parameters of every module on it, outermost first,
/// so that an inner module's parameter shadows an outer one's and the body's
/// own parameters, bound after, shadow both.
fn enter_scope(
    w: &mut Workspace,
    walk: &mut Walk,
    nodes: &[Node],
    stack: &mut [Visit],
    mut len: usize,
    parent: u32,
) -> Result<usize, SemanticFailure> {
    w.scope.clear();
    let mut module = parent;
    // The chain is one entry per open module plus the top level, and the
    // parser bounds open modules by `Limits::depth`, which the pool is
    // reserved to plus one.
    while module != NONE {
        w.scope.push(module);
        module = nodes[module as usize].parent;
    }
    w.scope.push(TOP);
    // Outermost module first: the last chain entry is `TOP`, the one before
    // it is the outermost module.
    let mut position = w.scope.len() - 1;
    while position > 0 {
        position -= 1;
        let module = nodes[w.scope[position] as usize];
        let mut current = module.a;
        loop {
            let n = nodes[current as usize];
            match n.kind {
                NodeKind::PartialApply | NodeKind::Apply => {
                    len = bind_list(w, walk, nodes, stack, len, n.b)?;
                    current = n.a;
                }
                NodeKind::Qualified => current = n.a,
                _ => break,
            }
        }
    }
    Ok(len)
}

/// Binds one definition's parameters and walks its body.
fn check_definition(
    w: &mut Workspace,
    walk: &mut Walk,
    nodes: &[Node],
    stack: &mut [Visit],
    id: u32,
) -> Result<(), SemanticFailure> {
    let item = nodes[id as usize];
    w.binders.clear();
    let mut len = 0;
    // The body first, so that the parameter domains pushed after it are
    // visited before it: the stack pops in reverse, and failures are reported
    // in source order.
    if item.b != NONE {
        len = push(stack, len, nodes, item.b)?;
    }
    len = enter_scope(w, walk, nodes, stack, len, item.parent)?;
    let mut current = item.a;
    loop {
        let n = nodes[current as usize];
        match n.kind {
            NodeKind::Apply | NodeKind::PartialApply => {
                len = bind_list(w, walk, nodes, stack, len, n.b)?;
                current = n.a;
            }
            // `def output:tag` names one entry of `output`; the tag is not a
            // reference.
            NodeKind::Qualified => current = n.a,
            _ => break,
        }
    }
    run(w, walk, nodes, stack, len)
}

/// Binds every element of a parameter or abstraction binder list, left to
/// right, so that a malformed element is reported in source order.
///
/// The comma chain is left-nested, so the leftmost element is the deepest. The
/// list is walked once to measure it and then once per element, which is
/// quadratic in a bound that is the parameter count of one definition — never
/// recursion over the tree, which the hot-path rules forbid.
///
/// Returns the traversal stack's new length: a domain binder pushes its domain
/// for the traversal to visit.
fn bind_list(
    w: &mut Workspace,
    walk: &mut Walk,
    nodes: &[Node],
    stack: &mut [Visit],
    mut len: usize,
    list: u32,
) -> Result<usize, SemanticFailure> {
    if list == NONE {
        return Ok(len);
    }
    let mut elements = 0u32;
    let mut element = list;
    loop {
        let n = nodes[element as usize];
        elements += 1;
        if n.kind == NodeKind::Binary && n.operator == Kind::Comma {
            element = n.a;
            continue;
        }
        break;
    }
    for position in 0..elements {
        let mut descents = elements - 1 - position;
        let mut current = list;
        while descents > 0 {
            current = nodes[current as usize].a;
            descents -= 1;
        }
        let n = nodes[current as usize];
        let one = if n.kind == NodeKind::Binary && n.operator == Kind::Comma {
            n.b
        } else {
            current
        };
        len = bind_one(w, walk, nodes, stack, len, one)?;
    }
    Ok(len)
}

fn bind_one(
    w: &mut Workspace,
    walk: &mut Walk,
    nodes: &[Node],
    stack: &mut [Visit],
    len: usize,
    element: u32,
) -> Result<usize, SemanticFailure> {
    let n = nodes[element as usize];
    match n.kind {
        NodeKind::Atom if n.operator == Kind::Name => bind(w, walk, n, false).map(|()| len),
        // `_` is an anonymous binder: it binds nothing and is never referenced.
        NodeKind::Atom if n.operator == Kind::Underscore => Ok(len),
        NodeKind::Spread => {
            let inner = nodes[n.a as usize];
            if inner.kind == NodeKind::Atom && inner.operator == Kind::Name {
                bind(w, walk, inner, true).map(|()| len)
            } else {
                Err(SemanticFailure::at(
                    ErrorCode::UnsupportedSemantics,
                    n.start,
                    n.end,
                    NONE,
                ))
            }
        }
        // `x in domain`: the left side binds, the right side is a reference
        // and is visited by the traversal.
        NodeKind::Binary if n.operator == Kind::In => {
            let left = nodes[n.a as usize];
            if left.kind != NodeKind::Atom || left.operator != Kind::Name {
                return Err(SemanticFailure::at(
                    ErrorCode::UnsupportedSemantics,
                    left.start,
                    left.end,
                    NONE,
                ));
            }
            let mut domain = nodes[n.b as usize];
            while domain.kind == NodeKind::Group && domain.a != NONE {
                domain = nodes[domain.a as usize];
            }
            if domain.kind == NodeKind::Atom && domain.operator == Kind::Name {
                // The domain uses incoming scope, before this binder shadows it.
                incoming_domain_reference(w, walk, domain)?;
                bind(w, walk, left, false)?;
                Ok(len)
            } else {
                bind(w, walk, left, false)?;
                push(stack, len, nodes, n.b)
            }
        }
        _ => Err(SemanticFailure::at(
            ErrorCode::UnsupportedSemantics,
            n.start,
            n.end,
            NONE,
        )),
    }
}

fn bind(
    w: &mut Workspace,
    walk: &mut Walk,
    name: Node,
    vararg: bool,
) -> Result<(), SemanticFailure> {
    if w.binders.len() >= w.limits.binders as usize {
        return Err(SemanticFailure::at(
            ErrorCode::SymbolCapacity,
            name.start,
            name.end,
            NONE,
        ));
    }
    walk.out.binders += 1;
    w.binders.push(Symbol {
        start: name.start,
        end: name.end,
        site: name.start,
        hash: (hash_of(walk.source, name.start, name.end) >> 16) as u16,
        arity: 0,
        flags: S_BINDER | if vararg { S_VARARG } else { 0 },
    });
    Ok(())
}

/// Pushes one node onto the traversal stack and returns the new length. The
/// stack's slice length is the depth limit, so the limit test is also the
/// bounds check of the write.
#[inline]
fn push(
    stack: &mut [Visit],
    len: usize,
    nodes: &[Node],
    node: u32,
) -> Result<usize, SemanticFailure> {
    if len >= stack.len() {
        let n = nodes[node as usize];
        return Err(SemanticFailure::at(
            ErrorCode::AdmitDepthCapacity,
            n.start,
            n.end,
            NONE,
        ));
    }
    stack[len] = Visit { node, mark: NONE };
    Ok(len + 1)
}

/// The traversal. One pop per node, an explicit stack, no recursion.
///
/// `nodes` and `stack` are local slices and `len` is a value, so the loop
/// keeps the stack cursor and both slice headers in registers across the
/// calls to `reference`, which takes the workspace to bind names in but never
/// touches the stack. The pop's bounds check is the loop's exit test.
fn run(
    w: &mut Workspace,
    walk: &mut Walk,
    nodes: &[Node],
    stack: &mut [Visit],
    mut len: usize,
) -> Result<(), SemanticFailure> {
    while let Some(&visit) = stack.get(len.wrapping_sub(1)) {
        len -= 1;
        if visit.node == NONE {
            // A binder scope closed: its binders stay in the pool, marked, so
            // a later use of the spelling is an escaped variable.
            for binder in &mut w.binders[visit.mark as usize..] {
                binder.flags |= S_STALE;
            }
            continue;
        }
        let n = nodes[visit.node as usize];
        match n.kind {
            // One `reference` site for both leaf kinds. `reference` is
            // `#[inline(always)]`, so a separate arm for the entity reference
            // duplicated the whole resolution body and cost more than the added
            // comparison saves. A bare name short-circuits on the first test.
            NodeKind::Atom => {
                if n.operator == Kind::Name {
                    reference(w, walk, n, false, 0, false)?;
                }
            }
            // A caret-prefixed entity reference resolves exactly like a bare
            // name whose spelling includes the caret: it is global, it is never
            // a binder (no binder list accepts one), and it fixes an arity on
            // first application like any other external relation.
            //
            // An arm of its own, although `reference` is `#[inline(always)]` and
            // this therefore duplicates the resolution body. Sharing the atom
            // arm's site instead put a second comparison on the path every atom
            // takes and cost 57,458 instructions of the ASCII admission stage
            // (receipt `performance-v1-syntax-repair-f7337c4.json`).
            NodeKind::Entity => {
                reference(w, walk, n, false, 0, false)?;
            }
            NodeKind::Apply => {
                let (count, spread) = count_arguments(nodes, n.b);
                let count = u8::try_from(count).map_err(|_| {
                    SemanticFailure::at(ErrorCode::ArityCapacity, n.start, n.end, NONE)
                })?;
                walk.out.applications += 1;
                if n.b != NONE {
                    len = push(stack, len, nodes, n.b)?;
                }
                let callee = nodes[n.a as usize];
                if (callee.kind == NodeKind::Atom && callee.operator == Kind::Name)
                    || callee.kind == NodeKind::Entity
                {
                    reference(w, walk, callee, true, count, spread)?;
                } else if callee.kind == NodeKind::Qualified {
                    len = qualified(w, walk, nodes, stack, len, n.a, true, count, spread)?;
                } else {
                    len = push(stack, len, nodes, n.a)?;
                }
            }
            NodeKind::PartialApply => {
                // Partial application and specialization: admitted explicitly,
                // and no argument count is checked or fixed by it.
                if n.b != NONE {
                    len = push(stack, len, nodes, n.b)?;
                }
                len = push(stack, len, nodes, n.a)?;
            }
            NodeKind::Binary if n.operator == Kind::Colon => {
                // Relational abstraction: the left side binds, the right side
                // is the body those binders are in scope for.
                let mark = w.binders.len() as u32;
                len = bind_list(w, walk, nodes, stack, len, n.a)?;
                if len + 1 >= stack.len() {
                    return Err(SemanticFailure::at(
                        ErrorCode::AdmitDepthCapacity,
                        n.start,
                        n.end,
                        NONE,
                    ));
                }
                stack[len] = Visit { node: NONE, mark };
                len = push(stack, len + 1, nodes, n.b)?;
            }
            NodeKind::Binary => {
                len = push(stack, len, nodes, n.b)?;
                len = push(stack, len, nodes, n.a)?;
            }
            // One link of an interpolated string: the chain so far and this
            // piece. A literal part is an atom the atom arm ignores; an
            // interpolated name is an ordinary name reference; a `%( … )` is a
            // whole expression. Pushing the piece first and the chain second
            // visits the literal left to right.
            NodeKind::Interpolation => {
                if n.b != NONE {
                    len = push(stack, len, nodes, n.b)?;
                }
                if n.a != NONE {
                    len = push(stack, len, nodes, n.a)?;
                }
            }
            NodeKind::Prefix => len = push(stack, len, nodes, n.a)?,
            NodeKind::Group | NodeKind::Spread => {
                if n.a != NONE {
                    len = push(stack, len, nodes, n.a)?;
                }
            }
            // `relation:member` reads one member of a module, which is
            // resolved, or one symbol-keyed entry of anything else, which is
            // admitted without resolving the member.
            NodeKind::Qualified => {
                len = qualified(w, walk, nodes, stack, len, visit.node, false, 0, false)?;
            }
            NodeKind::Conditional => {
                if n.c != NONE {
                    len = push(stack, len, nodes, n.c)?;
                }
                len = push(stack, len, nodes, n.b)?;
                len = push(stack, len, nodes, n.a)?;
            }
            // A definition or module inside an expression is not a form this
            // stage understands; the parser does not produce one today.
            NodeKind::Definition | NodeKind::Module => {
                return Err(SemanticFailure::at(
                    ErrorCode::UnsupportedSemantics,
                    n.start,
                    n.end,
                    NONE,
                ))
            }
        }
    }
    Ok(())
}

/// What a name resolved to: a binder of the body, a symbol of the pool (by
/// id), or a new global symbol just inserted (by id). The id lets a member
/// lookup continue from a module symbol.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Resolved {
    Binder,
    Symbol(u32),
}

/// Keeps incoming-domain resolution outside the ordinary binder loop.
#[inline(never)]
fn incoming_domain_reference(
    w: &mut Workspace,
    walk: &mut Walk,
    domain: Node,
) -> Result<(), SemanticFailure> {
    lookup::<true>(w, walk, domain, false, 0, false).map(|_| ())
}

/// Resolves one name reference and checks the arity of its application.
///
/// Inlined into `run`, its only caller: out of line, the seven-argument
/// call shape (marshaling in `run`, the prologue and epilogue, the `Result`
/// written through a pointer) cost about 50 instructions per reference, 14
/// per cent of the admission stage on the ASCII cohort, and the compiler
/// declined to inline a body of this size at two sites on its own.
#[inline(always)]
fn reference(
    w: &mut Workspace,
    walk: &mut Walk,
    name: Node,
    applied: bool,
    count: u8,
    spread: bool,
) -> Result<(), SemanticFailure> {
    lookup::<false>(w, walk, name, applied, count, spread).map(|_| ())
}

/// Resolves one bare name: the body's binders innermost first, then the
/// symbols visible from the body's module chain, innermost owner first, then
/// a builtin or a new external base relation.
#[inline(always)]
fn lookup<const INCOMING_DOMAIN: bool>(
    w: &mut Workspace,
    walk: &mut Walk,
    name: Node,
    applied: bool,
    count: u8,
    spread: bool,
) -> Result<Resolved, SemanticFailure> {
    walk.out.references += 1;
    let span = (name.start, name.end);
    let hash = hash_of(walk.source, name.start, name.end);
    let filter = (hash >> 16) as u16;

    // Binders of the definition being checked, innermost first.
    let mut escaped = NONE;
    let mut i = w.binders.len();
    while i > 0 {
        i -= 1;
        let binder = w.binders[i];
        if binder.hash == filter && same(walk.source, span, (binder.start, binder.end)) {
            if binder.flags & S_STALE == 0 {
                return Ok(Resolved::Binder);
            }
            escaped = binder.start;
        }
    }
    if !INCOMING_DOMAIN && escaped != NONE {
        return Err(SemanticFailure::at(
            ErrorCode::UnboundName,
            name.start,
            name.end,
            escaped,
        ));
    }

    // Definitions, modules, builtins and base relations already seen. The
    // loop keeps its shape from before modules: the first visible compatible
    // match returns. That is exact whenever the spelling is declared at one
    // owner level only, which `insert` records; a spelling declared at two
    // levels carries `SHADOWED` on every one of its symbols, and the first
    // match with that flag hands the whole probe to the out-of-line scan that
    // resolves the innermost level.
    let mask = w.index.len() - 1;
    let mut slot = hash as usize & mask;
    let mut matched: Option<Symbol> = None;
    while w.index[slot] != 0 {
        let id = (w.index[slot] - 1) as usize;
        let symbol = w.symbols[id];
        if symbol.hash == filter && same(walk.source, span, (symbol.start, symbol.end)) {
            let owner = w.owners[id].module;
            if owner & SHADOWED != 0 {
                return shadowed(w, walk, name, hash, applied, count, spread);
            }
            let mut position = 0;
            while position < w.scope.len() && w.scope[position] != owner {
                position += 1;
            }
            if position < w.scope.len() {
                if compatible(symbol, applied, count, spread) {
                    if applied
                        && symbol.flags & S_FIXED == 0
                        && !spread
                        && symbol.flags & S_BASE != 0
                    {
                        // The first application of an external base relation fixes
                        // its arity; every later one must agree with it.
                        w.symbols[id].arity = count;
                        w.symbols[id].flags |= S_FIXED;
                        w.symbols[id].site = name.start;
                    }
                    return Ok(Resolved::Symbol(id as u32));
                }
                matched = Some(symbol);
            }
        }
        slot = (slot + 1) & mask;
    }
    if let Some(symbol) = matched {
        let mut failure =
            SemanticFailure::at(ErrorCode::ArityMismatch, name.start, name.end, symbol.site);
        failure.found = count;
        failure.expected = symbol.arity;
        return Err(failure);
    }

    new_name(w, walk, name, hash, applied, count, spread)
}

/// The probe for a spelling declared at more than one owner level. Every
/// spelling match is placed on the body's module chain; the innermost position
/// wins, and among its clauses any compatible one admits. Out of line so that
/// `lookup`'s loop keeps its registers for the common, unshadowed case.
///
/// Returns the admitted symbol, an arity mismatch at the innermost visible
/// level, or `None` when no level on the chain declares the spelling.
#[inline(never)]
fn shadowed(
    w: &mut Workspace,
    walk: &mut Walk,
    name: Node,
    hash: u32,
    applied: bool,
    count: u8,
    spread: bool,
) -> Result<Resolved, SemanticFailure> {
    let span = (name.start, name.end);
    let filter = (hash >> 16) as u16;
    let mask = w.index.len() - 1;
    let mut slot = hash as usize & mask;
    let mut matched: Option<Symbol> = None;
    let mut best = usize::MAX;
    let mut admitted = NONE;
    while w.index[slot] != 0 {
        let id = (w.index[slot] - 1) as usize;
        let symbol = w.symbols[id];
        if symbol.hash == filter && same(walk.source, span, (symbol.start, symbol.end)) {
            let owner = w.owners[id].module & !SHADOWED;
            let mut position = 0;
            while position < w.scope.len() && w.scope[position] != owner {
                position += 1;
            }
            if position < w.scope.len() && position <= best {
                if position < best {
                    best = position;
                    matched = None;
                    admitted = NONE;
                }
                if compatible(symbol, applied, count, spread) {
                    if admitted == NONE {
                        admitted = id as u32;
                    }
                    if position == 0 {
                        break;
                    }
                } else {
                    matched = Some(symbol);
                }
            }
        }
        slot = (slot + 1) & mask;
    }
    if admitted != NONE {
        let id = admitted as usize;
        let symbol = w.symbols[id];
        if applied && symbol.flags & S_FIXED == 0 && !spread && symbol.flags & S_BASE != 0 {
            w.symbols[id].arity = count;
            w.symbols[id].flags |= S_FIXED;
            w.symbols[id].site = name.start;
        }
        return Ok(Resolved::Symbol(admitted));
    }
    if let Some(symbol) = matched {
        let mut failure =
            SemanticFailure::at(ErrorCode::ArityMismatch, name.start, name.end, symbol.site);
        failure.found = count;
        failure.expected = symbol.arity;
        return Err(failure);
    }
    new_name(w, walk, name, hash, applied, count, spread)
}

/// A new name: a declared builtin, or an external base relation. Both are
/// global, whatever module the use sits in.
#[inline(always)]
fn new_name(
    w: &mut Workspace,
    walk: &mut Walk,
    name: Node,
    hash: u32,
    applied: bool,
    count: u8,
    spread: bool,
) -> Result<Resolved, SemanticFailure> {
    let builtin = is_builtin(walk.source, name.start, name.end);
    let mut flags = if builtin { S_BUILTIN } else { S_BASE };
    let mut arity = 0;
    let mut site = NONE;
    if !builtin {
        walk.out.base_relations += 1;
        if applied && !spread {
            flags |= S_FIXED;
            arity = count;
            site = name.start;
        }
    }
    let id = w.symbols.len() as u32;
    insert(
        w,
        walk.source,
        hash,
        Symbol {
            start: name.start,
            end: name.end,
            site,
            hash: 0,
            arity,
            flags,
        },
        Owner::GLOBAL,
    )?;
    Ok(Resolved::Symbol(id))
}

/// Resolves one member spelling among the symbols owned by module node
/// `module`: any compatible clause admits, an incompatible one is an arity
/// mismatch, and none at all is an unknown member of that module.
#[allow(
    clippy::too_many_arguments,
    reason = "Module identity, source site and application shape are independent resolution inputs."
)]
fn member(
    w: &mut Workspace,
    walk: &mut Walk,
    module: u32,
    module_site: u32,
    name: Node,
    applied: bool,
    count: u8,
    spread: bool,
) -> Result<u32, SemanticFailure> {
    walk.out.references += 1;
    let span = (name.start, name.end);
    let hash = hash_of(walk.source, name.start, name.end);
    let filter = (hash >> 16) as u16;
    let mask = w.index.len() - 1;
    let mut slot = hash as usize & mask;
    let mut matched: Option<Symbol> = None;
    while w.index[slot] != 0 {
        let id = (w.index[slot] - 1) as usize;
        let symbol = w.symbols[id];
        if symbol.hash == filter
            && same(walk.source, span, (symbol.start, symbol.end))
            && w.owners[id].module & !SHADOWED == module
        {
            if compatible(symbol, applied, count, spread) {
                return Ok(id as u32);
            }
            matched = Some(symbol);
        }
        slot = (slot + 1) & mask;
    }
    if let Some(symbol) = matched {
        let mut failure =
            SemanticFailure::at(ErrorCode::ArityMismatch, name.start, name.end, symbol.site);
        failure.found = count;
        failure.expected = symbol.arity;
        return Err(failure);
    }
    Err(SemanticFailure::at(
        ErrorCode::UnknownMember,
        name.start,
        name.end,
        module_site,
    ))
}

/// Whether a qualified spine's base is a name this stage resolves — a bare name
/// or a caret-prefixed entity reference — rather than an expression it visits.
#[inline]
fn resolvable_base(base: Node) -> bool {
    (base.kind == NodeKind::Atom && base.operator == Kind::Name) || base.kind == NodeKind::Entity
}

/// Admits one qualified spine `base:m1:m2…`, applied or not.
///
/// The spine is walked from its base outward without recursion: its length is
/// counted once, then each step is reached by descending from the top, which
/// is quadratic in a bound that is the qualification depth of one expression.
/// A base that is a bare name, or a name instantiated with `[…]`, is resolved
/// here; any other base is pushed for the traversal. While the resolved
/// prefix is a module, each step is a member lookup; from the first step that
/// is not a module on, the rest is symbol-keyed access and the member names
/// are not references. The arity of an applied spine is checked at its last
/// step when that step resolved to a symbol.
#[allow(clippy::too_many_arguments)]
fn qualified(
    w: &mut Workspace,
    walk: &mut Walk,
    nodes: &[Node],
    stack: &mut [Visit],
    mut len: usize,
    node: u32,
    applied: bool,
    count: u8,
    spread: bool,
) -> Result<usize, SemanticFailure> {
    let mut steps = 0u32;
    let mut current = node;
    loop {
        let n = nodes[current as usize];
        if n.kind != NodeKind::Qualified {
            break;
        }
        steps += 1;
        current = n.a;
    }
    // `current` is the base. A `[…]` instantiation of a name is peeled: its
    // arguments are visited, and the name is the base.
    let mut base = nodes[current as usize];
    if base.kind == NodeKind::PartialApply {
        if base.b != NONE {
            len = push(stack, len, nodes, base.b)?;
        }
        base = nodes[base.a as usize];
        if !resolvable_base(base) {
            // `(expr)[…]:m`: the whole instantiation is an expression.
            return push(stack, len, nodes, current);
        }
    } else if !resolvable_base(base) {
        return push(stack, len, nodes, current);
    }
    let mut module = match lookup::<false>(w, walk, base, false, 0, false)? {
        Resolved::Symbol(id) if w.symbols[id as usize].flags & S_MODULE != 0 => id,
        _ => return Ok(len),
    };
    for step in 0..steps {
        // The `step`-th qualification from the base is `steps - 1 - step`
        // descents from the top.
        let mut descents = steps - 1 - step;
        let mut at = node;
        while descents > 0 {
            at = nodes[at as usize].a;
            descents -= 1;
        }
        let name = nodes[nodes[at as usize].b as usize];
        let last = step + 1 == steps;
        let owner = w.owners[module as usize].node;
        let site = w.symbols[module as usize].site;
        let (applied, count, spread) = if last {
            (applied, count, spread)
        } else {
            (false, 0, false)
        };
        let id = member(w, walk, owner, site, name, applied, count, spread)?;
        if w.symbols[id as usize].flags & S_MODULE == 0 {
            // A relation: whatever follows is symbol-keyed access.
            break;
        }
        module = id;
    }
    Ok(len)
}

/// Adds one symbol to the pool and its index. Duplicate spellings are kept:
/// several `def`s may define one relation, and a lookup probes them all.
///
/// `hash` is the spelling's full 32-bit hash, computed by the caller. Every
/// caller already has the spelling in hand and `lookup` has already hashed
/// it to scan the binders and probe the index, so taking the hash rather than
/// the span is what makes each name hashed exactly once per admission.
///
/// Inlined at both call sites (`declare` and `new_name`) so the five-argument
/// shape does not spill out of line on the admission hot path.
#[inline(always)]
fn insert(
    w: &mut Workspace,
    source: &[u8],
    hash: u32,
    mut symbol: Symbol,
    mut owner: Owner,
) -> Result<(), SemanticFailure> {
    if w.symbols.len() >= w.limits.symbols as usize {
        return Err(SemanticFailure::at(
            ErrorCode::SymbolCapacity,
            symbol.start,
            symbol.end,
            NONE,
        ));
    }
    symbol.hash = (hash >> 16) as u16;
    let id = w.symbols.len() as u32;
    let span = (symbol.start, symbol.end);
    let mask = w.index.len() - 1;
    let mut slot = hash as usize & mask;
    // The walk to the empty slot passes every earlier symbol of this spelling,
    // because they share this home slot. One declared by a different owner
    // makes the spelling shadowable: flag it and this symbol, so that a probe
    // meeting either takes the level-aware scan.
    while w.index[slot] != 0 {
        let other = (w.index[slot] - 1) as usize;
        let existing = w.symbols[other];
        if existing.hash == symbol.hash
            && w.owners[other].module & !SHADOWED != owner.module
            && same(source, span, (existing.start, existing.end))
        {
            w.owners[other].module |= SHADOWED;
            owner.module |= SHADOWED;
        }
        slot = (slot + 1) & mask;
    }
    w.symbols.push(symbol);
    w.owners.push(owner);
    w.index[slot] = id + 1;
    Ok(())
}

/// Arguments of one application: the length of its top-level comma chain, and
/// whether any of them is a spread, which makes the count a lower bound.
/// Each argument consumes a parsed node, so the u32 node limit bounds the count.
fn count_arguments(nodes: &[Node], list: u32) -> (u32, bool) {
    if list == NONE {
        return (0, false);
    }
    let mut count: u32 = 0;
    let mut spread = false;
    let mut element = list;
    loop {
        let n = nodes[element as usize];
        if n.kind == NodeKind::Binary && n.operator == Kind::Comma {
            if nodes[n.b as usize].kind == NodeKind::Spread {
                spread = true;
            }
            count += 1;
            element = n.a;
            continue;
        }
        if n.kind == NodeKind::Spread {
            spread = true;
        }
        count += 1;
        return (count, spread);
    }
}
