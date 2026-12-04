use super::{
    ErrorCode, Failure, Kind, Node, NodeKind, Token, Workspace, FLAG_DECLARE, FLAG_DOC, FLAG_TYPE,
    FLAG_VALUE, NONE,
};

// Continuations replace recursive descent: one bounded contiguous control stack.
// A frame records one pending prefix operator, binary operator, opener,
// application or conditional; operands and the infix loop need none. The tag
// selects one of those reductions and the binding minimum never exceeds the
// highest operator level plus one, so both fit in a byte and four frames share
// a cache line.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Frame {
    tag: u8,
    min: u8,
    pad: u16,
    a: u32,
    b: u32,
    c: u32,
}
impl Frame {
    /// A frame value with no meaning, used only to write into the frame pool's
    /// spare capacity when `Workspace::touch` forces first-touch page faults.
    /// It never enters a parse: `touch` leaves the pool's length at zero.
    #[cfg(feature = "measurement")]
    pub(super) const fn placeholder() -> Self {
        Self {
            tag: 0,
            min: 0,
            pad: 0,
            a: 0,
            b: 0,
            c: 0,
        }
    }

    fn new(tag: u32, min: u32, a: u32, b: u32, c: u32) -> Self {
        debug_assert!(tag <= 9 && min <= 22, "frame tag/min outside byte range");
        Self {
            tag: tag as u8,
            min: min as u8,
            pad: 0,
            a,
            b,
            c,
        }
    }
}
const _: () = assert!(std::mem::size_of::<Frame>() == 16 && std::mem::align_of::<Frame>() == 4);

struct Parser<'a> {
    w: &'a mut Workspace,
    pos: usize,
    last: u32,
}

/// Where [`Parser::string_pieces`] stopped: the literal is complete, or a
/// `%( … )` expression must be parsed and appended to the chain it carries.
enum Pieces {
    Done(u32),
    Expression(u32),
}

fn closing(k: Kind) -> Kind {
    match k {
        Kind::LParen => Kind::RParen,
        Kind::LBracket => Kind::RBracket,
        Kind::LBrace => Kind::RBrace,
        _ => Kind::Eof,
    }
}
fn is_close(k: Kind) -> bool {
    matches!(k, Kind::RParen | Kind::RBracket | Kind::RBrace)
}

// Numerical levels mirror the documented Rel binding order, not Rust's order.
fn binary(k: Kind) -> Option<(u32, bool)> {
    Some(match k {
        Kind::Colon | Kind::For | Kind::Pipe | Kind::From => (1, true),
        Kind::Xor => (2, true),
        Kind::Iff => (3, true),
        Kind::Semi => (4, false),
        Kind::Comma => (5, false),
        Kind::OverrideLeft | Kind::OverrideRight => (6, false),
        Kind::RestrictLeft | Kind::RestrictRight => (7, false),
        Kind::LeftImplies => (8, false),
        Kind::Implies => (9, true),
        Kind::Or => (10, false),
        Kind::And => (11, false),
        Kind::Equal
        | Kind::NotEqual
        | Kind::Less
        | Kind::LessEqual
        | Kind::Greater
        | Kind::GreaterEqual
        | Kind::In
        | Kind::CustomOp => (14, false),
        Kind::Union => (15, false),
        Kind::Plus | Kind::Minus | Kind::Intersection | Kind::CustomAdd => (16, false),
        Kind::Star | Kind::Slash | Kind::Percent | Kind::CustomMul => (17, false),
        Kind::Power => (19, true),
        Kind::Dot => (21, false),
        _ => return None,
    })
}

impl Parser<'_> {
    fn token(&self) -> Token {
        self.w.tokens[self.pos]
    }
    fn fail(&self, code: ErrorCode, expected: Kind) -> Failure {
        Failure::at(code, self.token(), expected)
    }
    fn push(&mut self, f: Frame) -> Result<(), Failure> {
        if self.w.frames.len() >= self.w.limits.depth as usize {
            return Err(self.fail(ErrorCode::DepthCapacity, Kind::Eof));
        }
        self.w.frames.push(f);
        Ok(())
    }
    #[allow(
        clippy::too_many_arguments,
        reason = "The constructor takes the independent fields of one flat syntax node."
    )]
    fn node(
        &mut self,
        kind: NodeKind,
        operator: Token,
        a: u32,
        b: u32,
        c: u32,
        start: u32,
        end: u32,
    ) -> Result<u32, Failure> {
        if self.w.nodes.len() >= self.w.limits.nodes as usize {
            return Err(self.fail(ErrorCode::NodeCapacity, Kind::Eof));
        }
        let id = self.w.nodes.len() as u32;
        self.w.nodes.push(Node {
            start,
            end,
            a,
            b,
            c,
            parent: self.w.modules.last().copied().unwrap_or(NONE),
            kind,
            operator: operator.kind,
            reserved: operator.start,
        });
        Ok(id)
    }
    fn expect(&mut self, expected: Kind, related: u32) -> Result<Token, Failure> {
        let t = self.token();
        if t.kind != expected {
            let mut e = self.fail(
                if is_close(expected) {
                    ErrorCode::UnclosedDelimiter
                } else {
                    ErrorCode::ExpectedToken
                },
                expected,
            );
            e.related = related;
            return Err(e);
        }
        self.pos += 1;
        Ok(t)
    }
    fn n(&self, id: u32) -> Node {
        self.w.nodes[id as usize]
    }

    /// Appends one piece to an interpolated string's left-nested chain. The
    /// chain link spans from the literal's opening quote to the piece's end, so
    /// the last link — the literal's root — spans the whole literal once its end
    /// is set at the closing quote.
    fn interpolation(&mut self, open: Token, chain: u32, piece: u32) -> Result<u32, Failure> {
        let end = self.n(piece).end;
        self.node(
            NodeKind::Interpolation,
            open,
            chain,
            piece,
            NONE,
            open.start,
            end,
        )
    }

    /// Consumes literal parts and interpolated names of one interpolated string
    /// until the literal closes or a `%( … )` expression begins. It never parses
    /// an expression itself: the caller pushes a continuation frame and re-enters
    /// the Pratt loop, so an interpolation nests on the bounded frame stack and
    /// not on the Rust stack.
    fn string_pieces(&mut self, open: u32, mut chain: u32) -> Result<Pieces, Failure> {
        let opening = self.w.tokens[open as usize];
        loop {
            let t = self.token();
            let index = self.pos as u32;
            match t.kind {
                Kind::StringPart | Kind::Name => {
                    self.pos += 1;
                    let piece = self.node(NodeKind::Atom, t, index, NONE, NONE, t.start, t.end)?;
                    chain = self.interpolation(opening, chain, piece)?;
                }
                Kind::InterpolationOpen => {
                    self.pos += 1;
                    return Ok(Pieces::Expression(chain));
                }
                Kind::StringClose => {
                    self.pos += 1;
                    let root = if chain == NONE {
                        self.node(
                            NodeKind::Interpolation,
                            opening,
                            NONE,
                            NONE,
                            NONE,
                            opening.start,
                            t.end,
                        )?
                    } else {
                        self.w.nodes[chain as usize].end = t.end;
                        chain
                    };
                    return Ok(Pieces::Done(root));
                }
                // The scanner emits exactly the four kinds above between an
                // opening and a closing quote run, so this is unreachable; it is
                // a bounded failure rather than a panic because the parser never
                // trusts the token stream's shape.
                _ => return Err(Failure::at(ErrorCode::ExpectedExpression, t, Kind::String)),
            }
        }
    }

    /// Iterative Pratt parse of one expression at binding minimum `minimum`.
    ///
    /// Three phases run in one loop over a local binding minimum `min`, so
    /// neither "parse an operand" nor "continue the infix loop" ever occupies
    /// the continuation stack: only a pending prefix operator, binary operator,
    /// opener, application or conditional does. Phase A consumes prefix
    /// operators and openers until `self.last` holds an operand. Phase B is the
    /// infix loop over `self.last` as left-hand side. Phase C pops one frame and
    /// either completes a node and resumes phase B, or advances a conditional
    /// and resumes phase A. Every frame's `min` field is the binding minimum to
    /// resume the infix phase with once that frame reduces.
    fn expression(&mut self, minimum: u32) -> Result<u32, Failure> {
        debug_assert!(self.w.frames.is_empty());
        let mut min = minimum;
        'operand: loop {
            // Phase A: prefix operators and openers, ending with one operand.
            loop {
                let t = self.token();
                let index = self.pos as u32;
                self.pos += usize::from(t.kind != Kind::Eof);
                match t.kind {
                    Kind::Name
                    | Kind::Number
                    | Kind::String
                    | Kind::RawString
                    | Kind::Character
                    | Kind::True
                    | Kind::False
                    | Kind::Underscore => {
                        self.last =
                            self.node(NodeKind::Atom, t, index, NONE, NONE, t.start, t.end)?;
                        break;
                    }
                    // An arm of its own. Folding it into the arm above, so that
                    // `Parser::node` had one call site for every leaf operand
                    // rather than two, put a comparison and a select on the path
                    // every atom takes and cost 30,143 instructions on the ASCII
                    // parse stage, about five per atom (receipt
                    // `performance-v1-syntax-repair-f7337c4.json`).
                    Kind::EntityRef => {
                        self.last =
                            self.node(NodeKind::Entity, t, index, NONE, NONE, t.start, t.end)?;
                        break;
                    }
                    Kind::StringOpen => match self.string_pieces(index, NONE)? {
                        Pieces::Done(node) => {
                            self.last = node;
                            break;
                        }
                        Pieces::Expression(chain) => {
                            self.push(Frame::new(9, min, index, chain, 0))?;
                            min = 1;
                        }
                    },
                    Kind::Minus
                    | Kind::Plus
                    | Kind::Not
                    | Kind::Exists
                    | Kind::Forall
                    | Kind::Hash => {
                        if t.kind == Kind::Hash && self.token().kind != Kind::LParen {
                            return Err(self.fail(ErrorCode::ExpectedToken, Kind::LParen));
                        }
                        let prec = match t.kind {
                            Kind::Not => 13,
                            Kind::Exists | Kind::Forall => 12,
                            Kind::Hash => 20,
                            _ => 18,
                        };
                        self.push(Frame::new(2, min, index, 0, 0))?;
                        min = prec;
                    }
                    Kind::LParen | Kind::LBrace => {
                        if self.token().kind == closing(t.kind) {
                            let end = self.token().end;
                            self.pos += 1;
                            self.last =
                                self.node(NodeKind::Group, t, NONE, NONE, NONE, t.start, end)?;
                            break;
                        }
                        self.push(Frame::new(4, min, index, 0, 0))?;
                        min = 1;
                    }
                    Kind::Colon => {
                        let name = self.token();
                        if !matches!(name.kind, Kind::Name | Kind::String | Kind::EntityRef) {
                            return Err(self.fail(ErrorCode::ExpectedName, Kind::Name));
                        }
                        self.pos += 1;
                        self.last = self.node(
                            NodeKind::Atom,
                            Token {
                                kind: Kind::Symbol,
                                ..t
                            },
                            index,
                            NONE,
                            NONE,
                            t.start,
                            name.end,
                        )?;
                        break;
                    }
                    Kind::If => {
                        self.push(Frame::new(6, min, index, 0, 0))?;
                        min = 1;
                    }
                    _ => return Err(Failure::at(ErrorCode::ExpectedExpression, t, Kind::Name)),
                }
            }
            loop {
                // Phase B: infix loop over `self.last` at binding minimum `min`.
                loop {
                    let lhs = self.last;
                    let t = self.token();
                    let index = self.pos as u32;
                    if matches!(t.kind, Kind::LParen | Kind::LBracket) && 20 >= min {
                        self.pos += 1;
                        if self.token().kind != closing(t.kind) {
                            self.push(Frame::new(5, min, lhs, index, 0))?;
                            min = 1;
                            continue 'operand;
                        }
                        // Empty argument lists close immediately and need no frame.
                        let end = self.expect(closing(t.kind), t.start)?;
                        self.last = self.node(
                            if t.kind == Kind::LBracket {
                                NodeKind::PartialApply
                            } else {
                                NodeKind::Apply
                            },
                            t,
                            lhs,
                            NONE,
                            NONE,
                            self.n(lhs).start,
                            end.end,
                        )?;
                    } else if t.kind == Kind::Ellipsis && 22 >= min {
                        self.pos += 1;
                        self.last = self.node(
                            NodeKind::Spread,
                            t,
                            lhs,
                            NONE,
                            NONE,
                            self.n(lhs).start,
                            t.end,
                        )?;
                    } else if t.kind == Kind::Colon
                        && t.start == self.n(lhs).end
                        && self.w.tokens.get(self.pos + 1).is_some_and(|r| {
                            r.start == t.end
                                && matches!(r.kind, Kind::Name | Kind::String | Kind::EntityRef)
                        })
                    {
                        let name = self.w.tokens[self.pos + 1];
                        self.pos += 2;
                        let rhs = self.node(
                            if name.kind == Kind::EntityRef {
                                NodeKind::Entity
                            } else {
                                NodeKind::Atom
                            },
                            name,
                            index + 1,
                            NONE,
                            NONE,
                            name.start,
                            name.end,
                        )?;
                        self.last = self.node(
                            NodeKind::Qualified,
                            t,
                            lhs,
                            rhs,
                            NONE,
                            self.n(lhs).start,
                            name.end,
                        )?;
                    } else if let Some((prec, right)) = binary(t.kind) {
                        if prec < min {
                            break;
                        }
                        self.pos += 1;
                        if matches!(t.kind, Kind::Comma | Kind::Semi) && is_close(self.token().kind)
                        {
                            break;
                        }
                        self.push(Frame::new(3, min, lhs, index, 0))?;
                        min = prec + u32::from(!right);
                        continue 'operand;
                    } else {
                        break;
                    }
                }
                // Phase C: reduce one pending frame, then resume the infix loop.
                let Some(f) = self.w.frames.pop() else {
                    return Ok(self.last);
                };
                match f.tag {
                    2 => {
                        let t = self.w.tokens[f.a as usize];
                        let child = self.last;
                        self.last = self.node(
                            NodeKind::Prefix,
                            t,
                            child,
                            NONE,
                            NONE,
                            t.start,
                            self.n(child).end,
                        )?;
                    }
                    3 => {
                        let t = self.w.tokens[f.b as usize];
                        let rhs = self.last;
                        self.last = self.node(
                            NodeKind::Binary,
                            t,
                            f.a,
                            rhs,
                            NONE,
                            self.n(f.a).start,
                            self.n(rhs).end,
                        )?;
                    }
                    4 => {
                        let open = self.w.tokens[f.a as usize];
                        let child = self.last;
                        let end = self.expect(closing(open.kind), open.start)?;
                        self.last = self.node(
                            NodeKind::Group,
                            open,
                            child,
                            NONE,
                            NONE,
                            open.start,
                            end.end,
                        )?;
                    }
                    5 => {
                        let open = self.w.tokens[f.b as usize];
                        let args = self.last;
                        let end = self.expect(closing(open.kind), open.start)?;
                        self.last = self.node(
                            if open.kind == Kind::LBracket {
                                NodeKind::PartialApply
                            } else {
                                NodeKind::Apply
                            },
                            open,
                            f.a,
                            args,
                            NONE,
                            self.n(f.a).start,
                            end.end,
                        )?;
                    }
                    6 => {
                        let t = self.w.tokens[f.a as usize];
                        self.expect(Kind::Then, t.start)?;
                        self.push(Frame::new(7, u32::from(f.min), f.a, self.last, 0))?;
                        min = 1;
                        continue 'operand;
                    }
                    7 => {
                        let t = self.w.tokens[f.a as usize];
                        self.expect(Kind::Else, t.start)?;
                        self.push(Frame::new(8, u32::from(f.min), f.a, f.b, self.last))?;
                        min = 1;
                        continue 'operand;
                    }
                    8 => {
                        let t = self.w.tokens[f.a as usize];
                        let other = self.last;
                        let end = self.expect(Kind::End, t.start)?;
                        self.last =
                            self.node(NodeKind::Conditional, t, f.b, f.c, other, t.start, end.end)?;
                    }
                    9 => {
                        let open = self.w.tokens[f.a as usize];
                        let expr = self.last;
                        self.expect(Kind::RParen, open.start)?;
                        let chain = self.interpolation(open, f.b, expr)?;
                        match self.string_pieces(f.a, chain)? {
                            Pieces::Done(node) => self.last = node,
                            Pieces::Expression(chain) => {
                                self.push(Frame::new(9, u32::from(f.min), f.a, chain, 0))?;
                                min = 1;
                                continue 'operand;
                            }
                        }
                    }
                    _ => unreachable!("private continuation tag"),
                }
                min = u32::from(f.min);
            }
        }
    }
}

pub(super) fn parse(w: &mut Workspace) -> Result<(), Failure> {
    let mut p = Parser {
        w,
        pos: 0,
        last: NONE,
    };
    while p.token().kind != Kind::Eof {
        p.item()?;
    }
    p.finish()
}

/// Whether the current token begins a top-level item; recovery resumes at
/// the next one. `doc` is contextual: a name carrying `FLAG_DOC` starts a doc
/// string item exactly when a string follows it.
fn starts_item(tokens: &[Token], pos: usize) -> bool {
    let t = tokens[pos];
    matches!(t.kind, Kind::Def | Kind::Module | Kind::At)
        || (t.kind == Kind::Name && t.flags == FLAG_DOC && tokens[pos + 1].kind == Kind::String)
}

/// Bounded multi-error parse. After a failure inside one top-level item, that
/// item's partial nodes are discarded, the failure is recorded in `sink`, and
/// parsing resumes at the next declaration keyword (or a module `end` while a
/// module is open). Scanner and capacity failures are terminal: they leave one
/// recorded failure. The returned `Recovery` reports how many failures were
/// recorded and whether the sink filled before the input was exhausted.
/// Resuming at `end` inside an expression such as `if … end` is a known
/// cascade source; the sink bound keeps such cascades finite.
pub(super) fn parse_recovering(w: &mut Workspace, sink: &mut [Failure]) -> Recovery {
    let mut p = Parser {
        w,
        pos: 0,
        last: NONE,
    };
    let mut recorded = 0usize;
    let mut record = |f: Failure, recorded: &mut usize| -> bool {
        if *recorded < sink.len() {
            sink[*recorded] = f;
            *recorded += 1;
            true
        } else {
            false
        }
    };
    while p.token().kind != Kind::Eof {
        let start = p.pos;
        let mark = p.w.nodes.len();
        match p.item() {
            Ok(()) => continue,
            Err(f) => {
                p.w.frames.clear();
                p.w.nodes.truncate(mark);
                if !record(f, &mut recorded) {
                    return Recovery {
                        failures: recorded as u32,
                        truncated: true,
                    };
                }
                if matches!(
                    f.code,
                    ErrorCode::DepthCapacity | ErrorCode::NodeCapacity | ErrorCode::TokenCapacity
                ) {
                    return Recovery {
                        failures: recorded as u32,
                        truncated: true,
                    };
                }
                // Guarantee progress, then synchronize on the next item start.
                if p.pos == start {
                    p.pos += usize::from(p.token().kind != Kind::Eof);
                }
                let open_module = !p.w.modules.is_empty();
                loop {
                    let k = p.token().kind;
                    if k == Kind::Eof
                        || starts_item(&p.w.tokens, p.pos)
                        || (open_module && k == Kind::End)
                    {
                        break;
                    }
                    p.pos += 1;
                }
            }
        }
    }
    if let Err(f) = p.finish() {
        let kept = record(f, &mut recorded);
        return Recovery {
            failures: recorded as u32,
            truncated: !kept,
        };
    }
    Recovery {
        failures: recorded as u32,
        truncated: false,
    }
}

/// Outcome of a recovering parse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recovery {
    /// Failures written to the sink, in source order.
    pub failures: u32,
    /// True when later failures may exist beyond the sink bound or a terminal
    /// capacity failure stopped the parse before the input was exhausted.
    pub truncated: bool,
}

impl Parser<'_> {
    fn finish(&mut self) -> Result<(), Failure> {
        if let Some(&module) = self.w.modules.last() {
            let mut e = self.fail(ErrorCode::UnclosedModule, Kind::End);
            e.related = self.w.nodes[module as usize].start;
            return Err(e);
        }
        Ok(())
    }

    /// One top-level item: an annotation, doc string, definition, module
    /// header, module end, or (for an otherwise empty source) a bare expression.
    fn item(&mut self) -> Result<(), Failure> {
        let p = self;
        let t = p.token();
        match t.kind {
            Kind::At => {
                p.pos += 1;
                if p.token().kind != Kind::Name {
                    return Err(p.fail(ErrorCode::ExpectedName, Kind::Name));
                }
                let value = p.expression(20)?;
                p.node(
                    NodeKind::Prefix,
                    t,
                    value,
                    NONE,
                    NONE,
                    t.start,
                    p.n(value).end,
                )?;
                if !matches!(p.token().kind, Kind::At | Kind::Def | Kind::Module) {
                    return Err(p.fail(ErrorCode::ExpectedDeclaration, Kind::Def));
                }
            }
            Kind::Name if t.flags == FLAG_DOC && p.w.tokens[p.pos + 1].kind == Kind::String => {
                p.pos += 2;
                if !matches!(p.token().kind, Kind::At | Kind::Def | Kind::Module) {
                    return Err(p.fail(ErrorCode::ExpectedDeclaration, Kind::Def));
                }
            }
            // `value type …` and `declare …` declarations are recognised by
            // their contextual spelling at item start and rejected explicitly;
            // anywhere else these spellings are ordinary names.
            Kind::Name
                if (t.flags == FLAG_VALUE
                    && p.w.tokens[p.pos + 1].kind == Kind::Name
                    && p.w.tokens[p.pos + 1].flags == FLAG_TYPE)
                    || (t.flags == FLAG_DECLARE && p.w.tokens[p.pos + 1].kind == Kind::Name) =>
            {
                return Err(p.fail(ErrorCode::UnsupportedSyntax, Kind::Def));
            }
            Kind::Def | Kind::Module => {
                p.pos += 1;
                // `def ^Person(x) = …` names an entity constructor relation, as
                // the reference grammar's `LhsId(ConstructorId)` does.
                if !matches!(p.token().kind, Kind::Name | Kind::EntityRef) {
                    return Err(p.fail(ErrorCode::ExpectedName, Kind::Name));
                }
                let header = p.expression(20)?;
                if t.kind == Kind::Module {
                    if p.w.modules.len() >= p.w.limits.depth as usize {
                        return Err(p.fail(ErrorCode::DepthCapacity, Kind::End));
                    }
                    let module = p.node(
                        NodeKind::Module,
                        t,
                        header,
                        NONE,
                        NONE,
                        t.start,
                        p.n(header).end,
                    )?;
                    p.w.modules.push(module);
                } else {
                    match p.token().kind {
                        Kind::Equal => {
                            p.pos += 1;
                        }
                        Kind::LBrace => (),
                        _ => return Err(p.fail(ErrorCode::ExpectedDefinitionBody, Kind::Equal)),
                    }
                    let body = p.expression(1)?;
                    p.node(
                        NodeKind::Definition,
                        t,
                        header,
                        body,
                        NONE,
                        t.start,
                        p.n(body).end,
                    )?;
                }
            }
            Kind::End => {
                let Some(module) = p.w.modules.pop() else {
                    return Err(p.fail(ErrorCode::UnexpectedToken, Kind::Eof));
                };
                p.w.nodes[module as usize].end = t.end;
                p.pos += 1;
            }
            Kind::Bound | Kind::Entity | Kind::Ic | Kind::With | Kind::From => {
                return Err(p.fail(ErrorCode::UnsupportedSyntax, Kind::Def));
            }
            _ if p.w.nodes.is_empty() => {
                p.expression(1)?;
                if p.token().kind != Kind::Eof {
                    return Err(p.fail(ErrorCode::UnexpectedToken, Kind::Eof));
                }
            }
            _ => return Err(p.fail(ErrorCode::ExpectedDeclaration, Kind::Def)),
        }
        Ok(())
    }
}
