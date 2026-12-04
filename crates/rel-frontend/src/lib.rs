//! Owned, bounded Rel-style syntax prototype. Parsing confers no execution authority.
//!
//! Tokens and nodes borrow source through byte ranges. Workspace allocation is
//! explicit; scanning and parsing never grow their buffers. Rich diagnostics
//! are constructed separately after failure.

mod admit;
pub mod corpus;
mod diagnostic;
mod lexer;
pub mod lower;
mod parser;

pub use admit::{Admission, Symbol, BUILTINS, S_BASE, S_BINDER, S_BUILTIN, S_DEF, S_MODULE};
pub use diagnostic::{enrich, enrich_lowering, enrich_semantic, Diagnostic, Excerpt, Label};
pub use lower::{Budget, LowerFailure, Lowering, Rir};
pub use parser::Recovery;

pub const NONE: u32 = u32::MAX;

#[repr(u16)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Eof,
    Name,
    Number,
    String,
    RawString,
    /// The opening quote run of an interpolated string literal. It keeps the
    /// discriminant the unused `InterpolatedString` kind had, so no earlier kind
    /// is renumbered.
    StringOpen,
    Symbol,
    Character,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Semi,
    Colon,
    Dot,
    Ellipsis,
    At,
    Hash,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Power,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    And,
    Or,
    Not,
    Implies,
    Iff,
    Xor,
    LeftImplies,
    RestrictLeft,
    RestrictRight,
    OverrideLeft,
    OverrideRight,
    Union,
    Intersection,
    In,
    Exists,
    Forall,
    Pipe,
    Def,
    Module,
    End,
    If,
    Then,
    Else,
    For,
    Where,
    With,
    Use,
    Bound,
    Entity,
    Ic,
    True,
    False,
    Underscore,
    From,
    As,
    CustomOp,
    CustomMul,
    CustomAdd,
    /// A caret-prefixed entity reference (`^Person`): one token spanning the
    /// caret and the identifier after it. New kinds are appended so that the
    /// discriminants of every earlier kind, and therefore the representation
    /// fingerprint of every source that uses none of them, are unchanged.
    EntityRef,
    /// One run of literal bytes between the delimiters and interpolations of an
    /// interpolated string. Its span excludes the quotes and the `%`.
    StringPart,
    /// The closing quote run of an interpolated string literal.
    StringClose,
    /// `%(`, which opens an interpolated expression inside a string.
    InterpolationOpen,
}

/// Contextual spellings. The reference keyword table reserves exactly the
/// `Kind` keywords above; `doc`, `value`, `type` and `declare` are ordinary
/// names everywhere except at the start of a top-level item, where the parser
/// recognises them through `Token::flags`. The scanner sets one of these on a
/// `Kind::Name` token and zero on every other token.
pub const FLAG_DOC: u16 = 1;
pub const FLAG_VALUE: u16 = 2;
pub const FLAG_TYPE: u16 = 3;
pub const FLAG_DECLARE: u16 = 4;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub start: u32,
    pub end: u32,
    pub kind: Kind,
    pub flags: u16,
    pub reserved: u32,
}

#[repr(u16)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Atom,
    Prefix,
    Binary,
    Group,
    Apply,
    PartialApply,
    Qualified,
    Spread,
    Conditional,
    Definition,
    Module,
    /// A caret-prefixed entity reference used as an operand or as the name of a
    /// definition. Its own kind rather than an `Atom` with a different operator
    /// so that the traversal's switch on `NodeKind` decides it, and the atom
    /// arm, which every bare name takes, keeps its single comparison.
    Entity,
    /// One link of an interpolated string's left-nested piece chain: `a` is the
    /// chain so far or [`NONE`], `b` is this piece — a literal-part atom, an
    /// interpolated name atom, or a full expression. The last link is the
    /// literal's root and spans the whole literal.
    Interpolation,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Node {
    pub start: u32,
    pub end: u32,
    pub a: u32,
    pub b: u32,
    pub c: u32,
    pub parent: u32,
    pub kind: NodeKind,
    pub operator: Kind,
    pub reserved: u32,
}

#[repr(u16)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorCode {
    SourceLimit,
    InvalidUtf8,
    TokenCapacity,
    NodeCapacity,
    DepthCapacity,
    UnexpectedCharacter,
    UnterminatedString,
    UnterminatedComment,
    ExpectedExpression,
    ExpectedToken,
    UnexpectedToken,
    UnclosedDelimiter,
    ExpectedDeclaration,
    ExpectedName,
    ExpectedDefinitionBody,
    UnclosedModule,
    UnsupportedSyntax,
    MalformedExponent,
    /// A `%` inside a string literal followed by neither an identifier start
    /// nor `(`. The reference's `staticChar` excludes `%`, so an unescaped one
    /// must open an interpolation; `\%` is the literal character.
    MalformedInterpolation,
    /// Interpolated string literals nested more deeply than the scanner's fixed
    /// level array admits.
    InterpolationDepth,
    // Semantic admission. These are produced only by `Workspace::admit`, never
    // by the scanner or the parser, and they carry their own `REL04xx` range
    // because `REL02xx` is the parser's and `REL03xx` is unsupported syntax.
    UnboundName,
    ArityMismatch,
    SymbolCapacity,
    AdmitDepthCapacity,
    UnsupportedSemantics,
    UnknownMember,
    // Lowering into the relational IR and its rule-contract backend. These are
    // produced only by `Workspace::lower`, never by the scanner, the parser or
    // admission, and they carry their own `REL05xx` range. New variants are
    // appended so that no earlier discriminant, and therefore no earlier
    // representation fingerprint, moves.
    UnboundVariable,
    NotStratifiable,
    BackendBudget,
    OutsideFragment,
    DisjunctionBound,
    // Sequencing failures are appended so existing error discriminants remain stable.
    AdmissionRequiresParse,
    LoweringRequiresAdmission,
    /// Malformed or unsupported arithmetic in a weighted cost definition.
    CostExpression,
    /// An argument list exceeds the frontend's stored arity representation.
    ArityCapacity,
}

impl ErrorCode {
    pub const fn id(self) -> &'static str {
        match self {
            Self::SourceLimit => "REL0001",
            Self::InvalidUtf8 => "REL0002",
            Self::TokenCapacity => "REL0003",
            Self::NodeCapacity => "REL0004",
            Self::DepthCapacity => "REL0005",
            Self::UnexpectedCharacter => "REL0101",
            Self::UnterminatedString => "REL0102",
            Self::UnterminatedComment => "REL0103",
            Self::ExpectedExpression => "REL0201",
            Self::ExpectedToken => "REL0202",
            Self::UnexpectedToken => "REL0203",
            Self::UnclosedDelimiter => "REL0204",
            Self::ExpectedDeclaration => "REL0205",
            Self::ExpectedName => "REL0206",
            Self::ExpectedDefinitionBody => "REL0207",
            Self::UnclosedModule => "REL0208",
            Self::UnsupportedSyntax => "REL0301",
            Self::MalformedExponent => "REL0104",
            Self::MalformedInterpolation => "REL0105",
            Self::InterpolationDepth => "REL0106",
            Self::UnboundName => "REL0401",
            Self::ArityMismatch => "REL0402",
            Self::ArityCapacity => "REL0407",
            Self::SymbolCapacity => "REL0403",
            Self::AdmitDepthCapacity => "REL0404",
            Self::UnsupportedSemantics => "REL0405",
            Self::UnknownMember => "REL0406",
            Self::UnboundVariable => "REL0501",
            Self::NotStratifiable => "REL0502",
            Self::BackendBudget => "REL0503",
            Self::OutsideFragment => "REL0504",
            Self::DisjunctionBound => "REL0505",
            Self::AdmissionRequiresParse => "REL0408",
            Self::LoweringRequiresAdmission => "REL0506",
            Self::CostExpression => "REL0507",
        }
    }

    /// Whether this code is produced by semantic admission rather than by the
    /// scanner or the parser. The two paths never share a code.
    pub const fn is_semantic(self) -> bool {
        matches!(
            self,
            Self::UnboundName
                | Self::ArityMismatch
                | Self::ArityCapacity
                | Self::SymbolCapacity
                | Self::AdmitDepthCapacity
                | Self::UnsupportedSemantics
                | Self::UnknownMember
                | Self::AdmissionRequiresParse
        )
    }

    /// Whether this code is produced by lowering rather than by the scanner,
    /// the parser or admission. The three paths never share a code.
    pub const fn is_lowering(self) -> bool {
        matches!(
            self,
            Self::UnboundVariable
                | Self::NotStratifiable
                | Self::BackendBudget
                | Self::OutsideFragment
                | Self::DisjunctionBound
                | Self::LoweringRequiresAdmission
                | Self::CostExpression
        )
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failure {
    pub start: u32,
    pub end: u32,
    pub related: u32,
    pub code: ErrorCode,
    pub expected: Kind,
}

impl Default for Failure {
    /// Placeholder for unused recovery sink slots; never produced by a parse
    /// (a real source-limit failure is only reported for oversized input, and
    /// `Recovery::failures` bounds the slots that were written).
    fn default() -> Self {
        Self {
            start: 0,
            end: 0,
            related: NONE,
            code: ErrorCode::SourceLimit,
            expected: Kind::Eof,
        }
    }
}

impl Failure {
    pub(crate) fn at(code: ErrorCode, token: Token, expected: Kind) -> Self {
        Self {
            start: token.start,
            end: token.end,
            related: NONE,
            code,
            expected,
        }
    }
}

/// A semantic admission failure: the use site, the definition or first-use site
/// that contradicts it, and the two argument counts when the code is an arity
/// mismatch. Separate from the compact syntax [`Failure`] so that the scanner
/// and parser path is untouched by admission, and the same size and alignment.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SemanticFailure {
    /// Primary span: the offending use.
    pub start: u32,
    pub end: u32,
    /// Secondary span start: the definition or arity-fixing first use, or
    /// [`NONE`] when the failure has no second site.
    pub related: u32,
    pub code: ErrorCode,
    /// Arguments at the use site, or 255 when the code is not an arity
    /// mismatch.
    pub found: u8,
    /// Arguments the definition or first use declares, or 255 as above.
    pub expected: u8,
}

impl SemanticFailure {
    pub const NOT_AN_ARITY: u8 = 255;

    pub(crate) fn at(code: ErrorCode, start: u32, end: u32, related: u32) -> Self {
        Self {
            start,
            end,
            related,
            code,
            found: Self::NOT_AN_ARITY,
            expected: Self::NOT_AN_ARITY,
        }
    }

    /// The compact syntax-failure view for callers that need only shared
    /// code and spans. Use `enrich_semantic` for a human diagnostic so the
    /// admission-only argument counts survive rendering.
    pub fn as_failure(self) -> Failure {
        Failure {
            start: self.start,
            end: self.end,
            related: self.related,
            code: self.code,
            expected: Kind::Eof,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub source_bytes: u32,
    pub tokens: u32,
    pub nodes: u32,
    pub depth: u32,
    /// Definitions, modules, base relations and builtins the symbol table
    /// holds for one admission. Exhaustion is `ErrorCode::SymbolCapacity`.
    pub symbols: u32,
    /// Binders one definition may have in flight, including those whose scope
    /// has closed but whose spelling is still owned by the definition.
    pub binders: u32,
    /// Relational-IR relations, including the auxiliaries binarization
    /// introduces. Exhaustion is `ErrorCode::BackendBudget`.
    pub relations: u32,
    /// Relational-IR rules after disjunction distribution and binarization.
    /// This is the declared expansion bound the architecture note requires:
    /// the pool is reserved to it and never grows.
    pub rules: u32,
    /// Relational-IR literals, counted after distribution copies them per rule.
    pub literals: u32,
    /// Relational-IR terms, counted after distribution copies them per rule.
    pub terms: u32,
    /// Value-dictionary entries: distinct typed literals of one program.
    pub values: u32,
    /// Disjuncts one definition may expand to. Exceeding it is
    /// `ErrorCode::DisjunctionBound`, never a silent approximation.
    pub disjuncts: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            source_bytes: 1 << 20,
            tokens: 1 << 18,
            nodes: 1 << 19,
            depth: 512,
            symbols: 1 << 14,
            binders: 256,
            relations: 1 << 10,
            rules: 1 << 12,
            literals: 1 << 14,
            terms: 1 << 15,
            values: 1 << 12,
            disjuncts: 64,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    // Resetting the state at each scan avoids a wrapping generation counter.
    Empty,
    Parsed,
    Admitted,
}

/// A compact parse tied to its source and an exclusively borrowed workspace.
///
/// No operation accepts replacement source bytes, and no mutable workspace
/// reference escapes this handle. Dropping it releases the workspace for reuse.
///
/// ```compile_fail,E0061
/// use ergodis_rel_frontend::{Limits, Workspace};
/// let mut w = Workspace::new(Limits::default()).unwrap();
/// let mut parsed = w.parse(b"def a = {1}").unwrap();
/// parsed.admit(b"def b = {2}");
/// ```
///
/// ```compile_fail,E0502
/// use ergodis_rel_frontend::{Limits, Workspace};
/// let mut source = b"def a = {1}".to_vec();
/// let mut w = Workspace::new(Limits::default()).unwrap();
/// let mut parsed = w.parse(&source).unwrap();
/// source[4] = b'b';
/// parsed.admit().unwrap();
/// ```
///
/// ```compile_fail,E0499
/// use ergodis_rel_frontend::{Limits, Workspace};
/// let mut w = Workspace::new(Limits::default()).unwrap();
/// let mut parsed = w.parse(b"def a = {1}").unwrap();
/// w.parse(b"def b = {2}").unwrap();
/// parsed.admit().unwrap();
/// ```
///
/// ```compile_fail,E0596
/// use ergodis_rel_frontend::{Limits, Workspace};
/// let mut w = Workspace::new(Limits::default()).unwrap();
/// let mut parsed = w.parse(b"def a = {1}").unwrap();
/// let mutable_workspace: &mut Workspace = &mut *parsed;
/// ```
///
/// ```compile_fail,E0061
/// use ergodis_rel_frontend::{Limits, Workspace};
/// let mut w = Workspace::new(Limits::default()).unwrap();
/// let mut parsed = w.parse(b"def a = {1}").unwrap();
/// parsed.lower(b"def b = {2}");
/// ```
pub struct ParsedSource<'workspace, 'source> {
    workspace: &'workspace mut Workspace,
    source: &'source [u8],
}

impl std::fmt::Debug for ParsedSource<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ParsedSource")
            .field("source_bytes", &self.source.len())
            .finish_non_exhaustive()
    }
}

impl std::ops::Deref for ParsedSource<'_, '_> {
    type Target = Workspace;

    #[inline]
    fn deref(&self) -> &Workspace {
        self.workspace
    }
}

impl ParsedSource<'_, '_> {
    /// Admit the source that produced this parse.
    #[inline]
    pub fn admit(&mut self) -> Result<Admission, SemanticFailure> {
        self.workspace.admit(self.source)
    }

    #[inline]
    pub fn lower(&mut self) -> Result<Lowering, LowerFailure> {
        self.workspace.lower(self.source)
    }

    #[inline]
    pub fn lower_with(&mut self, policy: lower::BodyPolicy) -> Result<Lowering, LowerFailure> {
        self.workspace.lower_with(self.source, policy)
    }

    #[inline]
    pub fn lower_boolean(&mut self) -> Result<Lowering, LowerFailure> {
        self.workspace.lower_boolean(self.source)
    }

    #[inline]
    pub fn lower_boolean_with(
        &mut self,
        policy: lower::BodyPolicy,
    ) -> Result<Lowering, LowerFailure> {
        self.workspace.lower_boolean_with(self.source, policy)
    }
}

/// All memory for the scan, the parse and the admission is allocated by `new`,
/// before any of their loops.
pub struct Workspace {
    tokens: Vec<Token>,
    nodes: Vec<Node>,
    frames: Vec<parser::Frame>,
    modules: Vec<u32>,
    /// Admission: definitions, modules, base relations and builtins.
    symbols: Vec<Symbol>,
    /// Admission: the owner of each symbol, parallel to `symbols` and read only
    /// after a spelling match, so that `Symbol` keeps its 16-byte probe shape.
    owners: Vec<admit::Owner>,
    /// Admission: the owning-module chain of the body being checked, innermost
    /// first, ending in `admit::TOP` for the top level.
    scope: Vec<u32>,
    /// Admission: an open-addressed index over `symbols`, holding symbol id + 1
    /// and zero for an empty slot. Its length is a power of two.
    index: Vec<u32>,
    /// Admission: the node id of every definition, in source order, recorded by
    /// the one pass that scans the node pool so that the body checks need no
    /// second scan of it. Bounded by `Limits::symbols`, because a declared
    /// definition also consumes a symbol slot.
    definitions: Vec<u32>,
    /// Admission: the node id of every module, in source order, recorded by the
    /// same pass and for the same reason — the lowering's own module pass would
    /// otherwise sweep the whole node pool before its first declaration, on
    /// every lowering including one that rejects at once. Bounded by
    /// `Limits::symbols`, because a declared module also consumes a symbol slot.
    module_nodes: Vec<u32>,
    /// Admission: the binders of the definition being checked.
    binders: Vec<Symbol>,
    /// Admission: the explicit traversal stack over the parse output. Each
    /// entry carries its own binder-count mark, so there is no separate scope
    /// pool.
    visits: Vec<admit::Visit>,
    /// Lowering: the relational IR and every pool its passes traverse in place.
    rir: Rir,
    limits: Limits,
    stage: Stage,
}

fn reservation_overflow() -> std::collections::TryReserveError {
    // A byte allocation larger than isize::MAX fails before calling the allocator.
    Vec::<u8>::new().try_reserve_exact(usize::MAX).unwrap_err()
}

fn checked_index_slots(bound: u32) -> Result<usize, std::collections::TryReserveError> {
    usize::try_from(bound)
        .ok()
        .and_then(|count| count.checked_mul(2))
        .and_then(|count| count.checked_next_power_of_two())
        .map(|count| count.max(16))
        .ok_or_else(reservation_overflow)
}

impl Workspace {
    pub fn new(limits: Limits) -> Result<Self, std::collections::TryReserveError> {
        let tokens = usize::try_from(limits.tokens).map_err(|_| reservation_overflow())?;
        let nodes = usize::try_from(limits.nodes).map_err(|_| reservation_overflow())?;
        let depth = usize::try_from(limits.depth).map_err(|_| reservation_overflow())?;
        let symbols = usize::try_from(limits.symbols).map_err(|_| reservation_overflow())?;
        let binders = usize::try_from(limits.binders).map_err(|_| reservation_overflow())?;
        let scope = depth.checked_add(1).ok_or_else(reservation_overflow)?;
        let index = checked_index_slots(limits.symbols)?;
        let mut result = Self {
            tokens: Vec::new(),
            nodes: Vec::new(),
            frames: Vec::new(),
            modules: Vec::new(),
            symbols: Vec::new(),
            owners: Vec::new(),
            scope: Vec::new(),
            index: Vec::new(),
            definitions: Vec::new(),
            module_nodes: Vec::new(),
            binders: Vec::new(),
            visits: Vec::new(),
            rir: Rir::new(limits)?,
            limits,
            stage: Stage::Empty,
        };
        result.tokens.try_reserve_exact(tokens)?;
        result.nodes.try_reserve_exact(nodes)?;
        result.frames.try_reserve_exact(depth)?;
        result.modules.try_reserve_exact(depth)?;
        result.symbols.try_reserve_exact(symbols)?;
        result.owners.try_reserve_exact(symbols)?;
        result.scope.try_reserve_exact(scope)?;
        result.definitions.try_reserve_exact(symbols)?;
        result.module_nodes.try_reserve_exact(symbols)?;
        result.binders.try_reserve_exact(binders)?;
        result.visits.try_reserve_exact(depth)?;
        // The index is the one admission pool that is written rather than
        // pushed. Its capacity is reserved here and the first admission sizes
        // and clears it, so `new` keeps touching no page it reserves.
        result.index.try_reserve_exact(index)?;
        Ok(result)
    }

    pub fn tokens(&self) -> &[Token] {
        &self.tokens
    }
    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }
    /// The symbol table of the last admission: definitions, modules, builtins
    /// and external base relations, in the order they were first seen.
    pub fn symbols(&self) -> &[Symbol] {
        &self.symbols
    }

    /// Semantic admission of the parse output: name binding and arity.
    ///
    /// This is a separate boundary after [`Workspace::parse`], and it must be
    /// given the exact source borrowed by the parsed handle. A successful
    /// compact parse is required; recovering diagnostic parses do not authorize
    /// admission. A successful parse is
    /// not admission: a source that parses may fail here, with a code in the
    /// `REL04xx` range that no syntax failure uses. Admission confers no
    /// execution authority either; it checks binding and arity and nothing else.
    fn admit(&mut self, source: &[u8]) -> Result<Admission, SemanticFailure> {
        if self.stage == Stage::Empty {
            return Err(SemanticFailure::at(
                ErrorCode::AdmissionRequiresParse,
                0,
                0,
                NONE,
            ));
        }
        self.stage = Stage::Parsed;
        let admitted = admit::admit(self, source)?;
        self.stage = Stage::Admitted;
        Ok(admitted)
    }

    /// Lowering of the admitted parse output into the relational IR.
    ///
    /// A third boundary after [`Workspace::admit`], with its own `REL05xx`
    /// range that no syntax or admission failure uses. It must be given the
    /// source borrowed by the parsed handle and an admission that succeeded
    /// on it. It reads the
    /// node pool and the source's name spellings and writes only into pools
    /// [`Workspace::new`] reserved. Lowering confers no execution authority
    /// either: it produces a relational IR and the summary below, and the
    /// projection into the core rule contract is a separate backend.
    fn lower(&mut self, source: &[u8]) -> Result<Lowering, LowerFailure> {
        if self.stage != Stage::Admitted {
            return Err(LowerFailure::at(
                ErrorCode::LoweringRequiresAdmission,
                0,
                0,
                NONE,
            ));
        }
        lower::lower::<false>(self, source, lower::BodyPolicy::default())
    }

    /// [`Workspace::lower`] under an explicit body policy, which decides how
    /// long a rule body the backend is left to join and therefore whether the
    /// lowering builds the auxiliary relations of a binarized chain.
    fn lower_with(
        &mut self,
        source: &[u8],
        policy: lower::BodyPolicy,
    ) -> Result<Lowering, LowerFailure> {
        if self.stage != Stage::Admitted {
            return Err(LowerFailure::at(
                ErrorCode::LoweringRequiresAdmission,
                0,
                0,
                NONE,
            ));
        }
        lower::lower::<false>(self, source, policy)
    }

    /// Lower signed integer equalities for the Boolean execution route.
    /// Weighted cost-defining sums remain in the existing lowering entry.
    fn lower_boolean(&mut self, source: &[u8]) -> Result<Lowering, LowerFailure> {
        self.lower_boolean_with(source, lower::BodyPolicy::default())
    }

    /// Boolean lowering under an explicit body policy.
    fn lower_boolean_with(
        &mut self,
        source: &[u8],
        policy: lower::BodyPolicy,
    ) -> Result<Lowering, LowerFailure> {
        if self.stage != Stage::Admitted {
            return Err(LowerFailure::at(
                ErrorCode::LoweringRequiresAdmission,
                0,
                0,
                NONE,
            ));
        }
        lower::lower::<true>(self, source, policy)
    }

    /// The relational IR left by the last [`Workspace::lower`].
    pub fn rir(&self) -> &Rir {
        &self.rir
    }

    /// Parse with the byte-oriented ASCII scanner and Unicode fallback.
    #[inline]
    pub fn parse<'w, 's>(&'w mut self, bytes: &'s [u8]) -> Result<ParsedSource<'w, 's>, Failure> {
        self.parse_variant::<true>(bytes)
    }

    /// The scalar-character variant is a matched experimental performance control.
    /// Both variants emit exactly the same token/node representation and errors.
    #[inline]
    pub fn parse_variant<'w, 's, const BYTE_SCAN: bool>(
        &'w mut self,
        bytes: &'s [u8],
    ) -> Result<ParsedSource<'w, 's>, Failure> {
        self.scan_variant::<BYTE_SCAN>(bytes)?;
        parser::parse(self)?;
        self.stage = Stage::Parsed;
        Ok(ParsedSource {
            workspace: self,
            source: bytes,
        })
    }

    /// Bounded multi-error parse with the byte-oriented scanner. See
    /// [`Workspace::parse_recovering_variant`].
    pub fn parse_recovering(&mut self, bytes: &[u8], sink: &mut [Failure]) -> Recovery {
        self.parse_recovering_variant::<true>(bytes, sink)
    }

    /// Bounded multi-error parse. Failures are written to `sink` in source
    /// order, at most `sink.len()` of them; a failed top-level item leaves no
    /// nodes, so `nodes()` afterwards holds exactly the items that parsed.
    /// Scanner and capacity failures are terminal and record one failure.
    /// This is a diagnostic mode; the compact single-failure `parse` remains
    /// the admission boundary and this mode never allocates.
    pub fn parse_recovering_variant<const BYTE_SCAN: bool>(
        &mut self,
        bytes: &[u8],
        sink: &mut [Failure],
    ) -> Recovery {
        if let Err(f) = self.scan_variant::<BYTE_SCAN>(bytes) {
            return match sink.first_mut() {
                Some(slot) => {
                    *slot = f;
                    Recovery {
                        failures: 1,
                        truncated: false,
                    }
                }
                None => Recovery {
                    failures: 0,
                    truncated: true,
                },
            };
        }
        parser::parse_recovering(self, sink)
    }

    fn scan_variant<const BYTE_SCAN: bool>(&mut self, bytes: &[u8]) -> Result<(), Failure> {
        self.stage = Stage::Empty;
        self.tokens.clear();
        self.nodes.clear();
        self.frames.clear();
        self.modules.clear();
        if bytes.len() > self.limits.source_bytes as usize || bytes.len() >= NONE as usize {
            return Err(Failure {
                start: 0,
                end: 0,
                related: NONE,
                code: ErrorCode::SourceLimit,
                expected: Kind::Eof,
            });
        }
        let source = std::str::from_utf8(bytes).map_err(|e| Failure {
            start: e.valid_up_to() as u32,
            end: (e.valid_up_to() + e.error_len().unwrap_or(1)).min(bytes.len()) as u32,
            related: NONE,
            code: ErrorCode::InvalidUtf8,
            expected: Kind::Eof,
        })?;
        lexer::scan::<BYTE_SCAN>(source, self)
    }

    /// Scan without parsing. This is a measurement boundary for attributing
    /// the scanner's cost, not an admission boundary: a source that scans is
    /// not thereby syntactically valid, and the tokens left behind are the
    /// same ones `parse_variant` would hand the parser. Scanning also
    /// invalidates any earlier admission on this workspace.
    #[cfg(feature = "measurement")]
    pub fn scan_only_variant<const BYTE_SCAN: bool>(
        &mut self,
        bytes: &[u8],
    ) -> Result<(), Failure> {
        self.scan_variant::<BYTE_SCAN>(bytes)
    }

    /// Writes one value into every 4 KiB of every preallocated pool's spare
    /// capacity and returns the number of pages written. `new` reserves
    /// capacity without touching it, so a fresh workspace's pages are unmapped
    /// until something writes to them and the first-use page faults are
    /// charged to whatever runs first. This makes that cost explicit and
    /// measurable; it is a cold-start measurement aid, never part of a parse.
    ///
    /// The pools' lengths stay at zero, so nothing here is ever read: the
    /// written values are page-touch traffic, not workspace state. A base page
    /// larger than 4 KiB only means the same page is touched more than once.
    #[cfg(feature = "measurement")]
    pub fn touch(&mut self) -> usize {
        fn fill<T: Copy>(pool: &mut Vec<T>, value: T) -> usize {
            let stride = (4096 / std::mem::size_of::<T>()).max(1);
            let spare = pool.spare_capacity_mut();
            let mut pages = 0;
            let mut i = 0;
            while i < spare.len() {
                spare[i].write(value);
                pages += 1;
                i += stride;
            }
            pages
        }
        let token = Token {
            start: 0,
            end: 0,
            kind: Kind::Eof,
            flags: 0,
            reserved: 0,
        };
        let node = Node {
            start: 0,
            end: 0,
            a: 0,
            b: 0,
            c: 0,
            parent: NONE,
            kind: NodeKind::Atom,
            operator: Kind::Eof,
            reserved: 0,
        };
        let symbol = Symbol {
            start: 0,
            end: 0,
            site: NONE,
            hash: 0,
            arity: 0,
            flags: 0,
        };
        fill(&mut self.tokens, token)
            + fill(&mut self.nodes, node)
            + fill(&mut self.frames, parser::Frame::placeholder())
            + fill(&mut self.modules, 0u32)
            + fill(&mut self.symbols, symbol)
            + fill(&mut self.owners, admit::Owner::placeholder())
            + fill(&mut self.scope, NONE)
            + fill(&mut self.index, 0u32)
            + fill(&mut self.definitions, 0u32)
            + fill(&mut self.module_nodes, 0u32)
            + fill(&mut self.binders, symbol)
            + fill(&mut self.visits, admit::Visit::placeholder())
            + self.rir.touch()
    }

    pub fn retained_bytes(&self) -> usize {
        self.tokens.capacity() * std::mem::size_of::<Token>()
            + self.nodes.capacity() * std::mem::size_of::<Node>()
            + self.frames.capacity() * std::mem::size_of::<parser::Frame>()
            + self.modules.capacity() * std::mem::size_of::<u32>()
            + self.symbols.capacity() * std::mem::size_of::<Symbol>()
            + self.owners.capacity() * std::mem::size_of::<admit::Owner>()
            + self.scope.capacity() * std::mem::size_of::<u32>()
            + self.index.capacity() * std::mem::size_of::<u32>()
            + self.definitions.capacity() * std::mem::size_of::<u32>()
            + self.module_nodes.capacity() * std::mem::size_of::<u32>()
            + self.binders.capacity() * std::mem::size_of::<Symbol>()
            + self.visits.capacity() * std::mem::size_of::<admit::Visit>()
            + self.rir.retained_bytes()
    }

    /// Representation fingerprint for differential controls, not a certificate/hash.
    pub fn fingerprint(&self) -> u64 {
        let mut state = 0xcbf29ce484222325u64;
        let mut mix = |v: u32| {
            state = (state ^ u64::from(v)).wrapping_mul(0x100000001b3);
        };
        for t in &self.tokens {
            mix(t.start);
            mix(t.end);
            mix(t.kind as u32);
        }
        for n in &self.nodes {
            for v in [
                n.start,
                n.end,
                n.a,
                n.b,
                n.c,
                n.parent,
                n.kind as u32,
                n.operator as u32,
            ] {
                mix(v);
            }
        }
        state
    }
}

const _: () = assert!(std::mem::size_of::<Token>() == 16 && std::mem::align_of::<Token>() == 4);
const _: () = assert!(std::mem::size_of::<Node>() == 32 && std::mem::align_of::<Node>() == 4);
const _: () = assert!(std::mem::size_of::<Failure>() == 16 && std::mem::align_of::<Failure>() == 4);

#[cfg(all(test, target_pointer_width = "32"))]
mod reservation_tests;
