//! Deterministic measurement cohorts for the owned Rel frontend.
//!
//! Every cohort is a pure function of its name and definition count, so a
//! source hash identifies the input exactly. Generation runs outside any
//! timed region. These are synthetic shapes for cost attribution, not a
//! conformance corpus: a win confined to one cohort is not a frontend claim.

use std::fmt::Write as _;

/// Source-shape cohorts frozen before comparing scanner variants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cohort {
    /// Pure ASCII definitions: operators, binders, application, modules.
    Ascii,
    /// The same shapes with Greek/CJK identifiers, Unicode operators and
    /// qualified Unicode symbols, so multi-byte scalars dominate scanning.
    Unicode,
    /// Definitions padded by line/block comments and plain, triple and raw
    /// string literals, so skipped bytes dominate token bytes.
    CommentString,
    /// The ASCII cohort with a syntax error inside the first definition.
    MalformedEarly,
    /// The ASCII cohort with a syntax error inside the last definition.
    MalformedLate,
    /// Definitions inside the positive Datalog fragment the rule backend
    /// represents, so that the lowering stage runs every pass to completion
    /// instead of rejecting at the first out-of-fragment construct. Fact
    /// clauses dominate; rule clauses recur at one in eight and a
    /// three-atom body that binarizes at one in sixty-four, so the relation
    /// and rule counts stay inside the backend's budgets while the source
    /// scales with the definition count.
    Datalog,
    /// Definitions inside the stratified fragment: two negated relations, one
    /// unary and one binary, and one universal whose witness is negated in a
    /// third layer. The definition count is the value dictionary's size, so
    /// the complement of the binary relation grows as `domain^2` while its
    /// closure grows linearly — which is the series that prices the
    /// per-stratum complement route ADR 0004 fixes.
    Stratified,
    /// The `stratified` shape with the negated binary relation's two columns
    /// over *disjoint* value sets: the first column's values are integers and
    /// the second's are symbols, so each occupies half of a value dictionary of
    /// `2N` and the two are of different typed-literal kinds. The definition count is that per-column size `N`, so
    /// the complement of the binary relation grows as `N²` against a dictionary
    /// of `2N` — which is the series that prices per-column domains, and which
    /// `stratified` deliberately cannot show because both its columns occupy the
    /// whole domain.
    Columns,
    /// The same at arity three, over three disjoint sets of `N`: integers,
    /// symbols and strings, so each column occupies a third of a dictionary of
    /// `3N`. Symbols and strings share the text kind, so this cohort has three
    /// disjoint value sets over two typed-literal kinds, which is what the
    /// per-column construction narrows by — it reads value sets, not types. It
    /// exists to measure where the route runs out at arity three, which is the
    /// arity milestone (b) could only derive.
    Columns3,
    /// Definitions inside the aggregation fragment milestone (c) adds: three
    /// aggregates over one weighted relation and one ordering comparison over
    /// the key set. The definition count is the key-set size, so the aggregates
    /// contribute one result tuple per key — linear — while the comparison's
    /// filter relation grows as the square, which is what makes the two costs
    /// separable in one series. Every `sum` result is a value the source never
    /// wrote, so the cohort also measures the dictionary extension.
    Aggregate,
}

impl Cohort {
    pub const ALL: [Cohort; 10] = [
        Cohort::Ascii,
        Cohort::Unicode,
        Cohort::CommentString,
        Cohort::MalformedEarly,
        Cohort::MalformedLate,
        Cohort::Datalog,
        Cohort::Stratified,
        Cohort::Columns,
        Cohort::Columns3,
        Cohort::Aggregate,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Cohort::Ascii => "ascii",
            Cohort::Unicode => "unicode",
            Cohort::CommentString => "comment-string",
            Cohort::MalformedEarly => "malformed-early",
            Cohort::MalformedLate => "malformed-late",
            Cohort::Datalog => "datalog",
            Cohort::Stratified => "stratified",
            Cohort::Columns => "columns",
            Cohort::Columns3 => "columns3",
            Cohort::Aggregate => "aggregate",
        }
    }

    /// Whether the cohort's definition count is a per-column domain size rather
    /// than an item count, which is what has to scale when the measurement is
    /// about the size of a complement.
    pub fn counts_domain(self) -> bool {
        matches!(
            self,
            Cohort::Stratified | Cohort::Columns | Cohort::Columns3 | Cohort::Aggregate
        )
    }

    pub fn parse_name(name: &str) -> Option<Cohort> {
        Cohort::ALL.into_iter().find(|c| c.name() == name)
    }

    /// Whether every well-formed parse of this cohort must succeed.
    pub fn expects_success(self) -> bool {
        !matches!(self, Cohort::MalformedEarly | Cohort::MalformedLate)
    }
}

/// Rule clauses of the positive fragment. Every one is a clause of a relation
/// the fact clauses already declare, so the relation count does not grow with
/// the definition count.
const DATALOG_RULES: [&str; 4] = [
    "def path(x, y) = edge(x, y) or exists(z: edge(x, z) and path(z, y))\n",
    "def near(x, y) = edge(x, y) and edge(y, x)\n",
    "def loop(x) = exists(y: edge(x, y) and edge(y, x))\n",
    "def ends(x, y) = edge(x, y) and near(x, y)\n",
];

/// The one clause whose body has three atoms, so binarization runs.
const DATALOG_BINARIZING: &str =
    "def three(a, d) = exists(b, c: edge(a, b) and edge(b, c) and edge(c, d))\n";

const ASCII_TEMPLATES: [&str; 8] = [
    "def path{i}(x, y) = edge{i}(x, y) or exists(z: edge{i}(x, z) and path{i}(z, y))\n",
    "def score{i}[k] = sum[v: weight{i}(k, v)] * 2 + count[w: item{i}(k, w)] - {i}\n",
    "def ready{i}(p) = person(p) and not blocked(p) implies (age(p) >= 18 or exempt{i}(p))\n",
    "def grid{i}(a, b, c) = (a + b) * c - a ^ 2 ^ b / (c % 3) = 0\n",
    "def qualified{i} = data{i} . column[x] . total[y] :> fold{i}[{i}]\n",
    "def pick{i}(t...) = if forall(x: member{i}(t..., x)) then first{i}(t...) else last{i}(t...) end\n",
    "module scope{i}\n  def inner{i}(x) = outer{i}(x, {i}) <++ base{i}(x)\n  def pair{i} = (1, :tag{i}); (2, :other{i})\nend\n",
    "def restrict{i}(x in domain{i}) = x <= {i} and {i} < x * 2 xor lifted{i}(x) iff observed{i}(x)\n",
];

const UNICODE_TEMPLATES: [&str; 8] = [
    "def πάθ{i}(χ, ψ) = ακμή{i}(χ, ψ) or exists(ζ: ακμή{i}(χ, ζ) and πάθ{i}(ζ, ψ))\n",
    "def σκορ{i}[κ] = sum[ν: βάρος{i}(κ, ν)] ⊗ 2 + count[ω: στοιχείο{i}(κ, ω)] - {i}\n",
    "def έτοιμος{i}(π) = άτομο(π) and not μπλοκ(π) implies (ηλικία(π) >= 18 or εξαίρεση{i}(π))\n",
    "def 格子{i}(α, β, γ) = (α + β) ⊗ γ - α ^ 2 ^ β / (γ % 3) = 0\n",
    "def ποιοτικό{i}:δ = δεδομένα{i} . στήλη[χ] . σύνολο[ψ] :> πτυχή{i}[{i}]\n",
    "def διαλέγω{i}(τ...) = if forall(χ: μέλος{i}(τ..., χ)) then πρώτο{i}(τ...) else τελευταίο{i}(τ...) end\n",
    "module πεδίο{i}\n  def εσωτερικό{i}(χ) = εξωτερικό{i}(χ, {i}) <++ βάση{i}(χ)\n  def ζεύγος{i} = (1, :ετικέτα{i}); (2, :άλλο{i})\nend\n",
    "def περιορισμός{i}(χ in πεδίο{i}) = χ <= {i} and {i} < χ ⊗ 2 xor ανυψωμένο{i}(χ) iff παρατηρήθηκε{i}(χ)\n",
];

const COMMENT_STRING_TEMPLATES: [&str; 4] = [
    "// definition {i}: a line comment describing the relation and its intended arity\ndef label{i} = \"plain string {i} with words and punctuation, nothing escaped\"\n",
    "/* block comment {i}\n   spanning several lines so the scanner skips\n   a paragraph before the next definition */\ndef doc{i} = \"\"\"triple\nquoted {i}\nblock\"\"\"\n",
    "def raw{i} = raw\"regex-like \\d+ {i} \\w* with backslashes kept\" // trailing note {i}\n",
    "def mixed{i}(x) = text{i}(x, \"value {i}\") and note{i}(x, raw\"\"\"raw\ntriple {i}\"\"\") /* inline {i} */ or fallback{i}(x)\n",
];

fn fill(template: &str, index: u32, out: &mut String) {
    let mut rest = template;
    while let Some(at) = rest.find("{i}") {
        out.push_str(&rest[..at]);
        write!(out, "{index}").expect("string write");
        rest = &rest[at + 3..];
    }
    out.push_str(rest);
}

/// Generate a cohort of `definitions` top-level items into `out` (cleared first).
pub fn generate(cohort: Cohort, definitions: u32, out: &mut Vec<u8>) {
    let mut text = String::new();
    // Every fact set is written as several `def` clauses of at most this many
    // tuples, because a `;`-chain is one left-nested node chain and admission
    // bounds its depth; several clauses of one relation are what Rel offers
    // instead, and the relation is the same either way.
    const CHUNK: usize = 32;
    let clause = |name: &str, tuples: &[String], text: &mut String| {
        for chunk in tuples.chunks(CHUNK) {
            let _ = writeln!(text, "def {name} = {{{}}}", chunk.join("; "));
        }
    };
    if cohort == Cohort::Aggregate {
        // `definitions` is the key-set size. Every key carries two weights, so
        // every group has two members and `sum` differs from `min` and `max`;
        // every `sum` result is `30·i`, which the source never writes, so the
        // dictionary grows by one entry per key at the aggregate boundary.
        let n = definitions.max(2);
        let keys: Vec<String> = (1..=n).map(|value| value.to_string()).collect();
        clause("k", &keys, &mut text);
        let mut weights: Vec<String> = Vec::new();
        for key in 1..=n {
            weights.push(format!("({key}, {})", key * 10));
            weights.push(format!("({key}, {})", key * 20));
        }
        clause("w", &weights, &mut text);
        text.push_str("def tot(a, s) = k(a) and s = sum[v: w(a, v)]\n");
        text.push_str("def cnt(a, s) = k(a) and s = count[v: w(a, v)]\n");
        text.push_str("def hi(a, s) = k(a) and s = max[v: w(a, v)]\n");
        // The one quadratic term: a filter relation over the key set, which is
        // what the byte bound sees while the aggregates stay linear.
        text.push_str("def rank(x, y) = k(x) and k(y) and x < y\n");
        out.clear();
        out.extend_from_slice(text.as_bytes());
        return;
    }
    if cohort == Cohort::Columns || cohort == Cohort::Columns3 {
        // `definitions` is the per-column domain size. The columns of the
        // negated relation draw from disjoint value sets of different kinds, so
        // the product of the column domains is `N^arity` against a dictionary of
        // `arity · N` — which is exactly the saving per-column domains buy and
        // the one the `stratified` cohort cannot show.
        let n = definitions.max(2);
        let ints: Vec<String> = (1..=n).map(|value| value.to_string()).collect();
        let tags: Vec<String> = (1..=n).map(|value| format!(":t{value}")).collect();
        let words: Vec<String> = (1..=n).map(|value| format!("\"w{value}\"")).collect();
        clause("dom", &ints, &mut text);
        clause("tag", &tags, &mut text);
        // A subset of `dom`, so the unary complement is over `dom`'s values
        // rather than over the whole dictionary.
        let odd: Vec<String> = (1..=n).step_by(2).map(|value| value.to_string()).collect();
        clause("s", &odd, &mut text);
        text.push_str("def only(x) = dom(x) and not s(x)\n");
        if cohort == Cohort::Columns {
            // A path through `dom × tag`, plus one integer related to every tag,
            // so the universal below is satisfied by exactly one value and its
            // witness's own complement is neither empty nor the whole column.
            let mut pairs: Vec<String> = (1..n)
                .map(|value| format!("({value}, :t{})", value + 1))
                .collect();
            pairs.extend((1..=n).map(|value| format!("(1, :t{value})")));
            clause("e", &pairs, &mut text);
            text.push_str("def gap(x, y) = dom(x) and tag(y) and not e(x, y)\n");
            text.push_str("def total(x) = dom(x) and forall(y in tag: e(x, y))\n");
        } else {
            clause("word", &words, &mut text);
            let triples: Vec<String> = (1..=n)
                .map(|value| format!("({value}, :t{value}, \"w{value}\")"))
                .collect();
            clause("t", &triples, &mut text);
            text.push_str("def hole(x, y, z) = dom(x) and tag(y) and word(z) and not t(x, y, z)\n");
        }
        out.clear();
        out.extend_from_slice(text.as_bytes());
        return;
    }
    if cohort == Cohort::Stratified {
        // `definitions` is the domain here rather than the item count: the
        // point of this cohort is a complement whose size is `domain^arity`,
        // so the value dictionary is what has to scale.
        let domain = definitions.max(2);
        let values: Vec<String> = (1..=domain).map(|value| value.to_string()).collect();
        clause("dom", &values, &mut text);
        // A path through the domain, plus one value related to every other, so
        // that the universal below is satisfied by exactly one value and its
        // witness's own complement is neither empty nor the whole domain.
        let mut pairs: Vec<String> = (1..domain)
            .map(|value| format!("({value}, {})", value + 1))
            .collect();
        pairs.extend((1..=domain).map(|value| format!("(1, {value})")));
        clause("e", &pairs, &mut text);
        let odd: Vec<String> = (1..=domain)
            .step_by(2)
            .map(|value| value.to_string())
            .collect();
        clause("s", &odd, &mut text);
        // A unary complement, a binary one, and a universal whose witness the
        // last layer negates in turn.
        text.push_str("def only(x) = dom(x) and not s(x)\n");
        text.push_str("def gap(x, y) = dom(x) and dom(y) and not e(x, y)\n");
        text.push_str("def total(x) = dom(x) and forall(y in dom: e(x, y))\n");
        out.clear();
        out.extend_from_slice(text.as_bytes());
        return;
    }
    if cohort == Cohort::Datalog {
        for index in 0..definitions {
            // One fact clause of `edge` per definition, so the dictionary and
            // the fact list grow with the source.
            writeln!(text, "def edge = {{({index}, {})}}", index + 1).expect("string write");
            if index.is_multiple_of(8) {
                text.push_str(DATALOG_RULES[(index as usize / 8) % DATALOG_RULES.len()]);
            }
            if index.is_multiple_of(64) {
                text.push_str(DATALOG_BINARIZING);
            }
        }
        out.clear();
        out.extend_from_slice(text.as_bytes());
        return;
    }
    let broken = "def broken{i} = (1, ]\n";
    for index in 0..definitions {
        let early = cohort == Cohort::MalformedEarly && index == 0;
        let late = cohort == Cohort::MalformedLate && index + 1 == definitions;
        let template = if early || late {
            broken
        } else {
            match cohort {
                Cohort::Ascii | Cohort::MalformedEarly | Cohort::MalformedLate => {
                    ASCII_TEMPLATES[index as usize % ASCII_TEMPLATES.len()]
                }
                Cohort::Unicode => UNICODE_TEMPLATES[index as usize % UNICODE_TEMPLATES.len()],
                Cohort::CommentString => {
                    COMMENT_STRING_TEMPLATES[index as usize % COMMENT_STRING_TEMPLATES.len()]
                }
                Cohort::Datalog
                | Cohort::Stratified
                | Cohort::Columns
                | Cohort::Columns3
                | Cohort::Aggregate => {
                    unreachable!("the fragment cohorts are generated above")
                }
            }
        };
        fill(template, index, &mut text);
    }
    out.clear();
    out.extend_from_slice(text.as_bytes());
}
