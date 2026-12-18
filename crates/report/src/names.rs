//! Finding the name a misspelling was meant to be.

/// Longer names are not compared; the cost grows with the square.
const MAX_COMPARED: usize = 64;
/// With more candidates than this of a fitting length, none is offered.
const MAX_CANDIDATES: usize = 4096;
/// Most characters of a quoted value in a message.
pub const MAX_QUOTED: usize = 60;

/// `text`, or its start and `...` when it is too long to quote in a message.
pub fn shorten(text: &str) -> String {
    match text.char_indices().nth(MAX_QUOTED) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text.to_owned(),
    }
}

/// The one candidate clearly nearest to `name`: at most one edit for each
/// three letters of `name`, where swapping two neighbours is one edit, and no
/// other candidate as near. The work is bounded: a name too long, or too many
/// candidates, gives no answer.
pub fn nearest<'a>(name: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let name: Vec<char> = name.chars().take(MAX_COMPARED + 1).collect();
    if name.len() > MAX_COMPARED {
        return None;
    }
    let allowed = name.len() / 3;
    let (mut best, mut least, mut tied) = (None, allowed + 1, false);
    let mut compared = 0;
    for candidate in candidates {
        let letters: Vec<char> = candidate.chars().take(MAX_COMPARED + 1).collect();
        if letters.len().abs_diff(name.len()) > allowed || best == Some(candidate) {
            continue;
        }
        compared += 1;
        if compared > MAX_CANDIDATES {
            return None;
        }
        let edits = distance(&name, &letters);
        if edits < least {
            (best, least, tied) = (Some(candidate), edits, false);
        } else if edits == least && best.is_some() {
            tied = true;
        }
    }
    best.filter(|_| !tied)
}

/// Insertions, deletions, substitutions and neighbour swaps between two names.
fn distance(left: &[char], right: &[char]) -> usize {
    let width = right.len() + 1;
    let mut cells = vec![0; (left.len() + 1) * width];
    for i in 0..=left.len() {
        for j in 0..=right.len() {
            let at = i * width + j;
            cells[at] = if i == 0 || j == 0 {
                i + j
            } else {
                let change = usize::from(left[i - 1] != right[j - 1]);
                let mut edits = (cells[at - width] + 1)
                    .min(cells[at - 1] + 1)
                    .min(cells[at - width - 1] + change);
                if i > 1 && j > 1 && left[i - 1] == right[j - 2] && left[i - 2] == right[j - 1] {
                    edits = edits.min(cells[at - 2 * width - 2] + 1);
                }
                edits
            };
        }
    }
    cells[left.len() * width + right.len()]
}
