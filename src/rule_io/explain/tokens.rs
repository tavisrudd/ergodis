//! The words and signs of a rule text, and its division into rules.

use super::Mistake;
use ergodis_report::Kind;
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Sign {
    Name,
    /// A word that is neither a name nor an integer.
    Word,
    Integer,
    Fraction,
    Quoted,
    Open,
    Close,
    Comma,
    Period,
    Arrow,
    Not,
    Comparison,
    Arithmetic,
    Other,
}
use Sign::*;

#[derive(Clone, Copy, Debug)]
pub(super) struct Token {
    pub sign: Sign,
    pub start: usize,
    pub end: usize,
}

impl Token {
    pub fn range(&self) -> Range<usize> {
        self.start..self.end
    }
}

/// Signs of more than one character come before their own beginnings.
const SIGNS: [(&str, Sign); 30] = [
    (":-", Arrow),
    ("<-", Other),
    ("->", Other),
    ("=>", Other),
    (":=", Other),
    ("\\+", Not),
    ("\\=", Comparison),
    ("!=", Comparison),
    ("<>", Comparison),
    ("<=", Comparison),
    (">=", Comparison),
    ("=<", Comparison),
    ("==", Comparison),
    ("=", Comparison),
    ("<", Comparison),
    (">", Comparison),
    ("≠", Comparison),
    ("≤", Comparison),
    ("≥", Comparison),
    ("!", Not),
    ("~", Not),
    ("¬", Not),
    ("+", Arithmetic),
    ("-", Arithmetic),
    ("*", Arithmetic),
    ("/", Arithmetic),
    ("(", Open),
    (")", Close),
    (",", Comma),
    (".", Period),
];

/// Each starts a comment in some language of rules.
const COMMENTS: [&str; 5] = ["%", "#", "//", "--", "/*"];

/// Counts the characters and tokens read, so that a test can bound them.
pub(super) fn step() {
    #[cfg(test)]
    super::tests::STEPS.set(super::tests::STEPS.get() + 1);
}

/// The tokens of `text`. The first comment is a mistake. So is a quote that
/// is never closed, and nothing after it is read.
pub(super) fn tokens(text: &str) -> (Vec<Token>, Vec<Mistake>, bool) {
    let (mut tokens, mut mistakes) = (Vec::<Token>::new(), Vec::new());
    let (mut at, mut depth, mut commented) = (0, 0_usize, false);
    // Whether no token stands before this place on its line.
    let mut fresh = true;
    while let Some(first) = text[at..].chars().next() {
        step();
        let rest = &text[at..];
        let word = |text: &str| {
            let inside = |c: char| c.is_alphanumeric() || c == '_';
            text.find(|c| !inside(c)).unwrap_or(text.len())
        };
        let last = tokens.last().filter(|last| last.end == at);
        if first.is_whitespace() {
            fresh |= first == '\n';
            at += first.len_utf8();
            continue;
        }
        // Inside brackets and after a value these could be meant as arithmetic,
        // but not at the start of a line.
        let value = |token: &Token| matches!(token.sign, Name | Word | Integer | Fraction);
        let starts = fresh || depth == 0 && !tokens.last().is_some_and(value);
        if starts && COMMENTS.iter().any(|sign| rest.starts_with(sign)) {
            let end = match rest.strip_prefix("/*") {
                Some(inside) => inside.find("*/").map_or(text.len(), |end| at + end + 4),
                None => at + rest.lines().next().unwrap_or_default().trim_end().len(),
            };
            if !commented {
                let message = "comments are not supported in the rules";
                mistakes.push(Mistake::new(
                    Kind::Input,
                    "unexpected-character",
                    message,
                    at..end,
                ));
            }
            (at, commented) = (end, true);
            continue;
        }
        let (sign, length) = if word(rest) > 0 {
            let length = word(rest);
            let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
            let after = rest[length..].strip_prefix('.').unwrap_or_default();
            let fraction = after[..word(after)].len();
            match &rest[..length] {
                whole if digits(whole) && after.starts_with(|c: char| c.is_ascii_digit()) => {
                    (Fraction, length + 1 + fraction)
                }
                whole if digits(whole) => (Integer, length),
                name if name.is_ascii() && first.is_ascii_alphabetic() => (Name, length),
                _ => (Word, length),
            }
        } else if matches!(first, '"' | '\'') && last.is_none_or(|t| !matches!(t.sign, Name | Word))
        {
            // A quote ends on its line. This reads no further than that.
            let end = rest[1..].find([first, '\n']).map(|end| end + 1);
            match end.filter(|&end| rest[end..].starts_with(first)) {
                Some(end) => (Quoted, end + 1),
                None => {
                    let message = format!("this text has no closing `{first}`");
                    let mistake = Mistake::new(Kind::Input, "unclosed-string", message, at..at + 1);
                    mistakes.push(mistake.label("opened here"));
                    return (tokens, mistakes, true);
                }
            }
        } else {
            let known = SIGNS.iter().find(|(sign, _)| rest.starts_with(sign));
            known.map_or((Other, first.len_utf8()), |&(text, sign)| {
                (sign, text.len())
            })
        };
        match sign {
            Open => depth += 1,
            Close => depth = depth.saturating_sub(1),
            _ => {}
        }
        fresh = false;
        let end = at + length;
        tokens.push(Token {
            sign,
            start: at,
            end,
        });
        at = end;
    }
    (tokens, mistakes, false)
}

/// The tokens of one rule without its period, and that period.
pub(super) type Piece = (Range<usize>, Option<Token>);

/// The rules, up to the first bracket that does not match another.
pub(super) fn pieces(
    tokens: &[Token],
    mistakes: &mut Vec<Mistake>,
    mut stopped: bool,
) -> Vec<Piece> {
    let (mut pieces, mut open) = (Vec::<Piece>::new(), Vec::<&Token>::new());
    let (mut start, mut arrow, mut ahead) = (0, false, 0);
    for (at, token) in tokens.iter().enumerate() {
        match token.sign {
            Open => open.push(token),
            Close if open.pop().is_none() => {
                let message = "this `)` closes nothing";
                mistakes.push(
                    Mistake::new(Kind::Input, "extra-bracket", message, token.range())
                        .label("every `(` before it is already closed"),
                );
                return pieces;
            }
            Arrow if open.is_empty() => arrow = true,
            Period if open.is_empty() => {
                pieces.push((start..at, Some(*token)));
                (start, arrow) = (at + 1, false);
            }
            Period => {
                // A period before the closing bracket does not end the rule.
                while ahead <= at
                    || matches!(tokens.get(ahead), Some(t) if !matches!(t.sign, Open | Close | Arrow))
                {
                    step();
                    ahead += 1;
                }
                if tokens.get(ahead).is_none_or(|next| next.sign != Close) {
                    break;
                }
            }
            // After a condition without a comma, the left side of a new rule.
            Name if arrow && open.is_empty() && tokens[at - 1].sign == Close => {
                let end = at + closing(&tokens[at..]);
                if tokens.get(end).is_some_and(|next| next.sign == Arrow) {
                    pieces.push((start..at, None));
                    (start, arrow) = (at, false);
                }
            }
            _ => {}
        }
    }
    if let (Some(open), false) = (open.last(), stopped) {
        let mistake = Mistake::new(
            Kind::Input,
            "unclosed-bracket",
            "this `(` is never closed",
            open.range(),
        );
        mistakes.push(mistake.label("opened here"));
        stopped = true;
    }
    if !stopped && start < tokens.len() {
        pieces.push((start..tokens.len(), None));
    }
    pieces
}

/// How many tokens a name and its brackets take.
pub(super) fn closing(tokens: &[Token]) -> usize {
    let mut depth = 0;
    for (at, token) in tokens.iter().enumerate().skip(1) {
        step();
        match token.sign {
            Open => depth += 1,
            Close => depth -= 1,
            _ => {}
        }
        if depth <= 0 {
            return at + usize::from(token.sign == Close);
        }
    }
    tokens.len()
}
