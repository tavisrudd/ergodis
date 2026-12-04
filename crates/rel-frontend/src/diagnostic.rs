use super::lower::LowerFailure;
use super::{Budget, ErrorCode, Failure, Kind, SemanticFailure, NONE};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Label {
    pub start: u32,
    pub end: u32,
    pub message: String,
}

/// Rich owned messages exist only on the diagnostic path, never in scan records.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub id: &'static str,
    pub message: String,
    pub primary: Label,
    pub secondary: Vec<Label>,
    pub notes: Vec<String>,
    pub help: Vec<String>,
    pub excerpts: Vec<Excerpt>,
}

/// Escaped, bounded source context. Columns refer to the rendered excerpt;
/// byte offsets in labels remain the machine-readable source authority.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Excerpt {
    pub line: usize,
    pub byte_column: usize,
    pub text: String,
    pub caret_column: usize,
    pub caret_width: usize,
    pub primary: bool,
    /// Human label for this excerpt. Machine offsets remain on `Label`.
    pub label: String,
}

fn excerpt(source: &str, start: usize, end: usize, primary: bool) -> Option<Excerpt> {
    let at = start.min(source.len());
    if !source.is_char_boundary(at) {
        return None;
    }
    let begin = source[..at].rfind('\n').map_or(0, |x| x + 1);
    let finish = source[at..].find('\n').map_or(source.len(), |x| at + x);
    let line = source[..begin].bytes().filter(|&b| b == b'\n').count() + 1;
    // Keep the error visible even when it occurs far along a long source line.
    let left = source[begin..at]
        .char_indices()
        .rev()
        .nth(59)
        .map_or(begin, |(offset, _)| begin + offset);
    let mut text = if left > begin {
        "…".to_owned()
    } else {
        String::new()
    };
    let mut column = text.chars().count();
    let mut caret_column = column;
    let mut caret_width = 0;
    let mut consumed = left;
    for (offset, ch) in source[left..finish].char_indices().take(140) {
        let position = left + offset;
        if position == at {
            caret_column = column;
        }
        let rendered = if ch == '\t' {
            "    ".to_owned()
        } else if ch.is_control() {
            ch.escape_default().to_string()
        } else {
            ch.to_string()
        };
        let width = rendered.chars().count();
        if position >= at && position < end {
            caret_width += width;
        }
        text.push_str(&rendered);
        column += width;
        consumed = position + ch.len_utf8();
    }
    if at == finish {
        caret_column = column;
    }
    if consumed < finish {
        text.push('…');
    }
    Some(Excerpt {
        line,
        byte_column: at - begin + 1,
        text,
        caret_column,
        caret_width: caret_width.max(1),
        primary,
        label: String::new(),
    })
}

fn spelling(kind: Kind) -> &'static str {
    match kind {
        Kind::RParen => "`)`",
        Kind::RBracket => "`]`",
        Kind::RBrace => "`}`",
        Kind::LParen => "`(`",
        Kind::Equal => "`=`",
        Kind::End => "`end`",
        Kind::Then => "`then`",
        Kind::Else => "`else`",
        Kind::Name => "an identifier or expression",
        Kind::Def => "a declaration",
        Kind::String => "a string",
        Kind::Eof => "end of input",
        _ => "the required token",
    }
}

/// Enrich a compact failure without changing acceptance or executing the source.
/// An error-only contextual scan finds the enclosing source line and delimiters;
/// exact offsets from the production parser remain authoritative.
pub fn enrich(source: &[u8], failure: Failure) -> Diagnostic {
    let message = match failure.code {
        ErrorCode::UnclosedDelimiter => format!(
            "unclosed delimiter: expected {}",
            spelling(failure.expected)
        ),
        ErrorCode::UnclosedModule => "module is missing `end`".into(),
        ErrorCode::ExpectedExpression => "expected an expression".into(),
        ErrorCode::ExpectedDefinitionBody => "definition needs `=` or a braced body".into(),
        ErrorCode::ExpectedToken => format!("expected {}", spelling(failure.expected)),
        ErrorCode::ExpectedName => "expected a definition or module name".into(),
        ErrorCode::ExpectedDeclaration => "expected a declaration".into(),
        ErrorCode::UnexpectedToken => "unexpected token after the preceding construct".into(),
        ErrorCode::UnexpectedCharacter => "character does not form a supported token".into(),
        ErrorCode::MalformedExponent => "numeric exponent needs at least one decimal digit".into(),
        ErrorCode::MalformedInterpolation => {
            "`%` in a string must be followed by an identifier or `(`".into()
        }
        ErrorCode::InterpolationDepth => {
            "interpolated string literals are nested more deeply than the scanner admits".into()
        }
        ErrorCode::UnterminatedString => "string literal is not terminated".into(),
        ErrorCode::UnterminatedComment => "block comment is not terminated".into(),
        ErrorCode::InvalidUtf8 => "source is not valid UTF-8".into(),
        ErrorCode::SourceLimit => "source exceeds the configured byte limit".into(),
        ErrorCode::TokenCapacity => "token workspace capacity exhausted".into(),
        ErrorCode::NodeCapacity => "syntax workspace capacity exhausted".into(),
        ErrorCode::DepthCapacity => "syntax nesting exceeds the configured workspace".into(),
        ErrorCode::UnsupportedSyntax => {
            "this Rel construct is not implemented in the prototype".into()
        }
        // Semantic admission. These never arise from the scanner or the
        // parser; `Workspace::admit` produces them at its boundary.
        ErrorCode::UnboundName => {
            "this name is a variable of the enclosing definition and is used outside the scope that binds it".into()
        }
        ErrorCode::ArityMismatch => {
            "this relation is applied to a different number of arguments than its definition or first use".into()
        }
        ErrorCode::ArityCapacity => {
            "this argument list exceeds the frontend's 255-argument representation".into()
        }
        ErrorCode::SymbolCapacity => "symbol workspace capacity exhausted".into(),
        ErrorCode::AdmitDepthCapacity => {
            "admission nesting exceeds the configured workspace".into()
        }
        ErrorCode::UnsupportedSemantics => {
            "this form is outside the binding and arity checks the prototype admits".into()
        }
        ErrorCode::UnknownMember => {
            "this module declares no member of this name".into()
        }
        ErrorCode::AdmissionRequiresParse => {
            "semantic admission requires a successful parse of this source".into()
        }
        // Lowering. These never arise from the scanner, the parser or
        // admission; `Workspace::lower` produces them at its boundary.
        ErrorCode::UnboundVariable => {
            "this variable is not bound by any positive body relation of the rule".into()
        }
        ErrorCode::NotStratifiable => {
            "this relation depends on itself through negation or aggregation, so no stratification exists".into()
        }
        ErrorCode::BackendBudget => {
            "the lowered program exceeds a budget of the rule backend".into()
        }
        ErrorCode::OutsideFragment => {
            "this construct is outside the fragment the rule backend represents".into()
        }
        ErrorCode::DisjunctionBound => {
            "distributing this definition's disjunctions exceeds the declared expansion bound".into()
        }
        ErrorCode::LoweringRequiresAdmission => {
            "lowering requires successful admission of the current parse".into()
        }
        ErrorCode::CostExpression => {
            "this cost definition must be a variable equal to a sum of nonnegative integer terms".into()
        }
    };
    let mut d = Diagnostic {
        id: failure.code.id(),
        primary: Label {
            start: failure.start,
            end: failure.end,
            message: message.clone(),
        },
        message,
        secondary: Vec::new(),
        notes: Vec::new(),
        help: Vec::new(),
        excerpts: Vec::new(),
    };
    if failure.related != NONE {
        d.secondary.push(Label {
            start: failure.related,
            end: failure.related.saturating_add(1),
            message: match failure.code {
                ErrorCode::UnboundName => "bound here, in a scope that has closed".into(),
                ErrorCode::ArityMismatch => "the arity is fixed here".into(),
                ErrorCode::UnknownMember => "the module is declared here".into(),
                ErrorCode::UnboundVariable => "the rule whose head this is".into(),
                ErrorCode::NotStratifiable => "the relation is declared here".into(),
                ErrorCode::OutsideFragment | ErrorCode::BackendBudget => {
                    "the declaration this contradicts".into()
                }
                _ => "construct opened here".into(),
            },
        });
    }
    match failure.code {
        ErrorCode::UnclosedDelimiter|ErrorCode::UnclosedModule => d.help.push(format!(
            "close the construct with {} before this point",spelling(failure.expected))),
        ErrorCode::UnterminatedString => d.help.push("add the matching quote delimiter; escape embedded quotes".into()),
        ErrorCode::UnterminatedComment => d.help.push("finish the comment with `*/`".into()),
        ErrorCode::MalformedExponent => d.help.push("add digits after `e` or `E` and its optional sign, for example `1e3` or `1e-3`; remove the exponent suffix if you intended an integer".into()),
        ErrorCode::MalformedInterpolation => d.help.push("write `%name` or `%(expression)`, or escape the sign as `\\%` for a literal per cent".into()),
        ErrorCode::InterpolationDepth => d.help.push("reduce the nesting of interpolated string literals; the scanner keeps a fixed level array and does not grow it".into()),
        ErrorCode::ExpectedDefinitionBody => d.help.push("for example: `def result = expression`".into()),
        ErrorCode::UnsupportedSyntax => d.notes.push("Rel-rich coverage is the target; this is a staged syntax prototype, not full Rel execution.".into()),
        ErrorCode::TokenCapacity|ErrorCode::NodeCapacity|ErrorCode::DepthCapacity
        |ErrorCode::SymbolCapacity|ErrorCode::AdmitDepthCapacity =>
            d.help.push("prepare a larger bounded workspace or reduce the input; the parser did not grow its buffers".into()),
        ErrorCode::UnboundName => d.help.push("bind the variable in this scope, or move the use inside the abstraction that binds it".into()),
        ErrorCode::ArityMismatch => d.help.push("give the relation the argument count its definition declares, or declare a vararg parameter such as `t...`".into()),
        ErrorCode::UnknownMember => d.help.push("declare the member inside the module, or qualify a relation that is not a module for symbol-keyed access".into()),
        ErrorCode::AdmissionRequiresParse => d.help.push("parse this source successfully, then admit it before lowering".into()),
        ErrorCode::UnsupportedSemantics => d.notes.push("This construct is outside the admitted semantic fragment.".into()),
        ErrorCode::UnboundVariable => d.help.push("give the variable a positive body relation that binds it, or remove it from the head".into()),
        ErrorCode::NotStratifiable => d.notes.push("Negation and aggregation must be stratified across layers; a non-stratified cycle is rejected, never approximated.".into()),
        ErrorCode::OutsideFragment => d.notes.push("The lowering fragment supports stratified Datalog with conjunction, disjunction, existentials, restricted universals, comparisons, aggregates, integer arithmetic, modules, and constants.".into()),
        ErrorCode::DisjunctionBound => d.help.push("raise the workspace's disjunct bound, or write the definition as several clauses".into()),
        ErrorCode::LoweringRequiresAdmission => d.help.push("admit the current parse successfully before lowering".into()),
        ErrorCode::CostExpression => d.notes.push("cost definitions support at most 16 variable or nonnegative integer summands; subtraction, multiplication and other arithmetic are refused.".into()),
        ErrorCode::BackendBudget => d.notes.push("The budget and the numbers are checked before anything is built, so nothing partially lowered is executed.".into()),
        _ => (),
    }
    if let Ok(s) = std::str::from_utf8(source) {
        if let Some(e) = excerpt(s, failure.start as usize, failure.end as usize, true) {
            d.excerpts.push(e);
        }
        for label in &d.secondary {
            if let Some(mut e) = excerpt(s, label.start as usize, label.end as usize, false) {
                e.label.clone_from(&label.message);
                d.excerpts.push(e);
            }
        }
        if let Some(found) = s.get(failure.start as usize..failure.end as usize) {
            let shown: String = found
                .chars()
                .take(40)
                .flat_map(char::escape_default)
                .collect();
            d.primary.message = if found.is_empty() {
                "input ends here".into()
            } else {
                format!("found `{shown}`")
            };
        }
        if let Some(primary) = d.excerpts.iter_mut().find(|e| e.primary) {
            primary.label.clone_from(&d.primary.message);
        }
    }
    d
}

impl Diagnostic {
    /// Plain rendering is independent of parsing and can be replaced by a UI adapter.
    pub fn render(&self) -> String {
        let mut s = format!(
            "error[{}]: {}\n  --> bytes {}..{}\n",
            self.id, self.message, self.primary.start, self.primary.end
        );
        use std::fmt::Write;
        for e in &self.excerpts {
            let marker = if e.primary { '^' } else { '-' };
            let label = &e.label;
            let _ = writeln!(
                s,
                "  --> line {}, byte column {}\n{:>5} | {}\n      | {}{} {}",
                e.line,
                e.byte_column,
                e.line,
                e.text,
                " ".repeat(e.caret_column),
                marker.to_string().repeat(e.caret_width),
                label
            );
        }
        for label in &self.secondary {
            let _ = writeln!(
                s,
                "  ::: bytes {}..{}: {}",
                label.start, label.end, label.message
            );
        }
        for note in &self.notes {
            let _ = writeln!(s, "  = note: {note}");
        }
        for help in &self.help {
            let _ = writeln!(s, "  = help: {help}");
        }
        s
    }
}

/// Preserve admission-only facts while sharing the compact syntax renderer.
/// This runs only after semantic admission has rejected the source.
pub fn enrich_semantic(source: &[u8], failure: SemanticFailure) -> Diagnostic {
    let mut diagnostic = enrich(source, failure.as_failure());
    if failure.code == ErrorCode::ArityMismatch
        && failure.found != SemanticFailure::NOT_AN_ARITY
        && failure.expected != SemanticFailure::NOT_AN_ARITY
    {
        diagnostic.notes.push(format!(
            "found {} argument{}, expected {}",
            failure.found,
            if failure.found == 1 { "" } else { "s" },
            failure.expected
        ));
    }
    diagnostic
}

/// Enrich a lowering failure. Beside what [`enrich`] renders from the compact
/// view, a `REL0503` gains a note naming the budget, what the program needs and
/// what the backend admits, because those numbers do not fit the compact
/// 16-byte failure record every renderer shares.
pub fn enrich_lowering(source: &[u8], failure: LowerFailure) -> Diagnostic {
    let mut d = enrich(source, failure.as_failure());
    match failure.budget {
        Budget::None => (),
        // The one marker that names a shape rather than a budget, so it reports
        // no numbers: there is no bound to compare against.
        Budget::GroundBody => d.notes.push(
            "a conjunction of ground atoms is a truth value, and the rule contract has no \
             carrier for one: it holds relations of one to four columns and nothing else"
                .into(),
        ),
        Budget::ClosedForall => d.notes.push(
            "a universal quantifier with no free variable has no witness relation column; \
             bind at least one outer variable in the quantified body"
                .into(),
        ),
        Budget::ClosedNegation => d.notes.push(
            "a compound negation with no free variable has no witness relation column; \
             bind at least one outer variable in the negated formula"
                .into(),
        ),
        budget => d.notes.push(format!(
            "{}: the program needs {} and the backend admits {}",
            budget.name(),
            failure.found,
            failure.limit
        )),
    }
    d
}

#[cfg(test)]
mod tests;
