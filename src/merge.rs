//! Chat minutes and their section in the wiki, changed on both sides (docs/CHAT-MINUTES.md
//! §2): the sender edits the message, people edit the page. The bot carries the message's
//! changes into the section and never replaces what a person wrote there.
//!
//! The bot keeps, for each line of the message as it last carried it over, the line of the
//! section that holds it ([`Pair`]: the same line in Outline's own Markdown, as the wiki gave
//! it back after the write), or that the section does not hold it. A change of the message
//! is then applied line by line to the section as it is now:
//!
//! - a line the message changed or deleted is replaced only where the wiki still has the
//!   bot's line word for word;
//! - a new line goes in after the line it follows in the message;
//! - a change whose lines were changed in the wiki too is not applied, and said
//!   ([`Merged::skipped`]): the wiki keeps its version, the message keeps its own;
//! - lines the message did not touch are never written, and lines people added are nobody's
//!   but theirs.
//!
//! So the bot only ever removes a line it wrote itself and nobody changed since.

use serde::{Deserialize, Serialize};

/// A line of the message as it was last carried over, and the section's line that holds it
/// (None: the section does not have it: the change was skipped, or Outline's answer could not
/// be matched to it).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Pair {
    pub chat: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wiki: Option<String>,
}

/// The result of [`merge`] (kept in the state while it is written: `Filing::writing`).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Merged {
    /// The section's text now: the wiki's, with the message's changes.
    pub text: String,
    /// The message's changes that were not applied (its new lines): the wiki had changed the
    /// lines they replace.
    pub skipped: Vec<String>,
    /// The section has lines the message has not, or the other way round (people changed it
    /// there, or a change was skipped): the page is ahead of the message.
    pub ahead: bool,
    /// The section differs from the wiki's: there is something to write.
    pub changed: bool,
    /// For each line of the message: the line of `text` that holds it.
    carried: Vec<Option<usize>>,
    /// The message's lines.
    chat: Vec<String>,
    /// How many lines `text` has.
    lines: usize,
}

/// One line of a text and whether an empty line stands before it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Line {
    text: String,
    gap: bool,
}

fn lines(text: &str) -> Vec<Line> {
    let mut out = Vec::new();
    let mut gap = false;
    for l in text.lines() {
        if l.trim().is_empty() {
            gap = !out.is_empty();
            continue;
        }
        out.push(Line {
            text: l.trim_end().to_owned(),
            gap,
        });
        gap = false;
    }
    out
}

fn text_of(lines: &[Line]) -> String {
    let mut out = String::new();
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            out.push_str(if l.gap { "\n\n" } else { "\n" });
        }
        out.push_str(&l.text);
    }
    out
}

/// A line as it is compared with the wiki's: its letters, digits and signs (emoji and other
/// non-ASCII symbols), without ASCII punctuation, spacing and case. Outline's Markdown changes
/// escapes, list marks and spacing whenever it writes a page anew, never the words: so a line
/// only Outline rewrote is still the bot's, and a line where a person changed a word, a
/// number, a mark like ✅ or a ticked box is theirs. (A person's change of the formatting
/// alone, bold or a list mark, is not told apart from Outline's.)
pub(crate) fn key(line: &str) -> String {
    // (Outline's escapes are backslashes; the separators of a number, a date or a time
    // between two digits are a person's: "1,5" is not "15", "1.12." not "11.2.")
    let chars: Vec<char> = line.chars().filter(|c| *c != '\\').collect();
    let digit = |i: Option<usize>| {
        i.and_then(|i| chars.get(i))
            .is_some_and(char::is_ascii_digit)
    };
    let k: String = (chars.iter().enumerate())
        .filter(|&(i, c)| {
            c.is_alphanumeric()
                || !(c.is_ascii() || c.is_whitespace())
                || (matches!(c, '.' | ',' | ':' | '/' | '-')
                    && digit(i.checked_sub(1))
                    && digit(Some(i + 1)))
        })
        .map(|(_, c)| *c)
        .filter(|c| !matches!(c, '\u{fe0e}' | '\u{fe0f}' | '\u{200b}' | '\u{200d}'))
        .flat_map(char::to_lowercase)
        .collect();
    if k.is_empty() {
        line.chars().filter(|c| !c.is_whitespace()).collect()
    } else {
        k
    }
}

fn keys(text: &str) -> Vec<String> {
    lines(text).iter().map(|l| key(&l.text)).collect()
}

/// Lines compared one with each other at most in [`matches`] (a table of `u32`s): beyond it
/// the lines between the common start and end are not matched (they count as changed, which
/// is safe: nothing of them is replaced). A message of tens of thousands of short lines
/// would otherwise take gigabytes at every tick.
const MATCH_CELLS: usize = 4_000_000;

/// The longest common subsequence of `a` and `b`: for each element of `a` the element of `b`
/// it is matched with. The common start and end are matched first (usually all but a few
/// lines), the rest by a table.
fn matches<T: PartialEq>(a: &[T], b: &[T]) -> Vec<Option<usize>> {
    let mut out = vec![None; a.len()];
    let pre = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let suf = (a[pre..].iter().rev())
        .zip(b[pre..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    for (i, o) in out.iter_mut().enumerate().take(pre) {
        *o = Some(i);
    }
    for k in 0..suf {
        out[a.len() - 1 - k] = Some(b.len() - 1 - k);
    }
    let (a_mid, b_mid) = (&a[pre..a.len() - suf], &b[pre..b.len() - suf]);
    if a_mid.len().saturating_mul(b_mid.len()) <= MATCH_CELLS {
        for (i, at) in table_matches(a_mid, b_mid).into_iter().enumerate() {
            out[pre + i] = at.map(|j| pre + j);
        }
    }
    out
}

/// [`matches`] by the full table.
fn table_matches<T: PartialEq>(a: &[T], b: &[T]) -> Vec<Option<usize>> {
    let (n, m) = (a.len(), b.len());
    let mut len = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            len[i][j] = if a[i] == b[j] {
                len[i + 1][j + 1] + 1
            } else {
                len[i + 1][j].max(len[i][j + 1])
            };
        }
    }
    let mut out = vec![None; n];
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if a[i] == b[j] {
            out[i] = Some(j);
            i += 1;
            j += 1;
        } else if len[i + 1][j] >= len[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// A change of the message: `base[from..to]` became `new[with.0..with.1]`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Hunk {
    from: usize,
    to: usize,
    with: (usize, usize),
}

/// The changes from `a` to `b`, and for each line of `a` that stays the line of `b` it is.
fn hunks(a: &[&str], b: &[&str]) -> (Vec<Hunk>, Vec<Option<usize>>) {
    let m = matches(a, b);
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        if i < a.len() && m[i] == Some(j) {
            i += 1;
            j += 1;
            continue;
        }
        let (from, with) = (i, j);
        while i < a.len() && m[i].is_none() {
            i += 1;
        }
        j = if i < a.len() {
            m[i].unwrap_or(b.len())
        } else {
            b.len()
        };
        if i - from == j - with {
            // as many lines as before: each one changed by itself (a line the wiki changed
            // too holds up only its own change)
            out.extend((0..i - from).map(|k| Hunk {
                from: from + k,
                to: from + k + 1,
                with: (with + k, with + k + 1),
            }));
        } else {
            out.push(Hunk {
                from,
                to: i,
                with: (with, j),
            });
        }
    }
    (out, m)
}

/// A line of the section being put together: its text, the line of the wiki's section it is
/// (None: a new line of the message's), and the line of the message it holds.
#[derive(Clone)]
struct Out {
    line: Line,
    wiki: Option<usize>,
    chat: Option<usize>,
}

/// The message's changes (from the lines in `pairs` to `new`) applied to the wiki's section
/// (`wiki`). With no pairs (nothing written yet) and an empty section the result is `new`.
pub fn merge(pairs: &[Pair], new: &str, wiki: &str) -> Merged {
    let (new, wiki) = (lines(new), lines(wiki));
    let base: Vec<&str> = pairs.iter().map(|p| p.chat.as_str()).collect();
    let fresh: Vec<&str> = new.iter().map(|l| l.text.as_str()).collect();
    // where the wiki still has the bot's lines word for word ([`key`])
    let held: Vec<(usize, &str)> = (pairs.iter().enumerate())
        .filter_map(|(i, p)| Some((i, p.wiki.as_deref()?)))
        .collect();
    let k: Vec<String> = held.iter().map(|(_, l)| key(l)).collect();
    let w: Vec<String> = wiki.iter().map(|l| key(&l.text)).collect();
    let found = matches(&k, &w);
    let mut place: Vec<Option<usize>> = vec![None; pairs.len()];
    for ((i, _), at) in held.iter().zip(&found) {
        place[*i] = *at;
    }
    let (changes, stays) = hunks(&base, &fresh);
    // a line of the message as it was: where the wiki has it; `anchor`: one that stays
    let at = |b: usize| place[b];
    let anchor = |b: usize| stays[b].and(place[b]);

    let mut out: Vec<Out> = (wiki.iter().cloned().enumerate())
        .map(|(i, line)| Out {
            line,
            wiki: Some(i),
            chat: None,
        })
        .collect();
    // the lines of the message that did not change: the section's lines that hold them
    for (b, n) in stays.iter().enumerate() {
        if let (Some(n), Some(i)) = (n, at(b)) {
            out[i].chat = Some(*n);
        }
    }
    let now = |out: &[Out], wiki_line: usize| out.iter().position(|o| o.wiki == Some(wiki_line));
    let mut skipped = Vec::new();
    for h in &changes {
        let mut lines: Vec<Out> = (h.with.0..h.with.1)
            .map(|n| Out {
                line: new[n].clone(),
                wiki: None,
                chat: Some(n),
            })
            .collect();
        let places: Vec<Option<usize>> = (h.from..h.to).map(at).collect();
        if !lines.is_empty() && places.iter().any(Option::is_none) {
            // lines changed in the message and in the wiki: the wiki keeps its own
            let theirs: Vec<Line> = lines.into_iter().map(|o| o.line).collect();
            skipped.push(text_of(&theirs));
            continue;
        }
        // where the new lines go: where the first old one stood; with none, after the line
        // they follow in the message, else before the one they precede (the neighbour the
        // wiki still has; the nearest one otherwise), else at the end
        let i = match places.first().copied().flatten() {
            Some(first) => {
                if let Some(o) = lines.first_mut() {
                    o.line.gap = wiki[first].gap;
                }
                now(&out, first)
            }
            None => {
                let after = |b: Option<usize>| {
                    let mut i = now(&out, b?)? + 1;
                    // behind the new lines an earlier change put there
                    while out.get(i).is_some_and(|o| o.wiki.is_none()) {
                        i += 1;
                    }
                    Some(i)
                };
                let before = |b: Option<usize>| now(&out, b?);
                after(h.from.checked_sub(1).and_then(anchor))
                    .or_else(|| before((h.to < base.len()).then(|| anchor(h.to)).flatten()))
                    .or_else(|| after((0..h.from).rev().find_map(anchor)))
                    .or_else(|| before((h.to..base.len()).find_map(anchor)))
            }
        };
        let i = i.unwrap_or(out.len());
        out.splice(i..i, lines);
        // the old lines the wiki still has go (of deleted lines: those nobody changed there)
        out.retain(|o| !o.wiki.is_some_and(|w| places.contains(&Some(w))));
    }
    let mut carried = vec![None; new.len()];
    for (i, o) in out.iter().enumerate() {
        if let Some(n) = o.chat {
            carried[n] = Some(i);
        }
    }
    let ahead = out.iter().any(|o| o.chat.is_none()) || carried.iter().any(Option::is_none);
    let changed =
        out.len() != wiki.len() || (out.iter().enumerate()).any(|(i, o)| o.wiki != Some(i));
    let text: Vec<Line> = out.into_iter().map(|o| o.line).collect();
    Merged {
        text: text_of(&text),
        skipped,
        ahead,
        changed,
        carried,
        chat: fresh.iter().map(|l| (*l).to_owned()).collect(),
        lines: text.len(),
    }
}

/// A text's stamp across Outline's round trip: the same for the same lines by their words
/// and signs ([`key`]).
pub fn stamp(text: &str) -> u64 {
    crate::minutes::exact(&keys(text).join("\n"))
}

/// The section as the wiki has it, against the message as it was carried over: for each line
/// of the message (`pairs`) the section's line that still holds it, and the section's lines.
/// None: `text` is not the message the pairs are of.
pub fn held(pairs: &[Pair], text: &str, wiki: &str) -> Option<(Vec<Option<usize>>, Vec<String>)> {
    if !carried(pairs, text) {
        return None;
    }
    let wiki: Vec<String> = lines(wiki).into_iter().map(|l| l.text).collect();
    let held: Vec<(usize, &str)> = (pairs.iter().enumerate())
        .filter_map(|(i, p)| Some((i, p.wiki.as_deref()?)))
        .collect();
    let k: Vec<String> = held.iter().map(|(_, l)| key(l)).collect();
    let w: Vec<String> = wiki.iter().map(|l| key(l)).collect();
    let mut place = vec![None; pairs.len()];
    for ((i, _), at) in held.iter().zip(matches(&k, &w)) {
        place[*i] = at;
    }
    Some((place, wiki))
}

/// Whether `text` is the message as it was last carried over (nothing new to carry).
pub fn carried(pairs: &[Pair], text: &str) -> bool {
    let new = lines(text);
    pairs.len() == new.len() && pairs.iter().zip(&new).all(|(p, l)| p.chat == l.text)
}

impl Merged {
    /// Whether `section` (as the wiki has it) is this result, written: the same lines by
    /// their words ([`key`]).
    pub fn is(&self, section: &str) -> bool {
        keys(&self.text) == keys(section)
    }

    /// The pairs to keep once the section is written: `read_back` is the section as the wiki
    /// gave it back, the lines written in Outline's own Markdown. They are paired one for one
    /// when they read the same line after line, else by their words (Outline split or joined
    /// some, or a person saved in between: a line not found again is not the bot's).
    pub fn pairs(&self, read_back: &str) -> Vec<Pair> {
        let back = lines(read_back);
        let (wrote, got) = (keys(&self.text), keys(read_back));
        let line_now: Vec<Option<usize>> = if wrote == got {
            (0..self.lines).map(Some).collect()
        } else {
            matches(&wrote, &got)
        };
        (self.chat.iter().zip(&self.carried))
            .map(|(chat, at)| Pair {
                chat: chat.clone(),
                wiki: at.and_then(|i| line_now[i]).map(|i| back[i].text.clone()),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "## Bins\n\nToo many bins.\n\n✅ Yellow ones\n\n➡️ Ben: order them\n\n## Garden\n\nNothing yet.";

    /// The pairs after the bot wrote `base` and the wiki gave back `kept`.
    fn pairs(base: &str, kept: &str) -> Vec<Pair> {
        merge(&[], base, "").pairs(kept)
    }

    fn m(base: &str, kept: &str, new: &str, wiki: &str) -> Merged {
        merge(&pairs(base, kept), new, wiki)
    }

    #[test]
    fn the_first_write_is_the_message() {
        let r = m("", "", BASE, "");
        assert_eq!(r.text, BASE);
        assert!(!r.ahead && r.skipped.is_empty());
    }

    #[test]
    fn an_edit_of_the_message_alone_changes_only_its_lines() {
        // Outline gave the section back in its own Markdown
        let kept = BASE.replace("➡️ Ben: order them", "➡️ Ben\\: order them");
        let new = BASE.replace("Yellow ones", "Yellow and blue ones");
        let r = m(BASE, &kept, &new, &kept);
        assert_eq!(
            r.text,
            kept.replace("Yellow ones", "Yellow and blue ones"),
            "the untouched lines stay as the wiki has them"
        );
        assert!(!r.ahead && r.skipped.is_empty());
    }

    #[test]
    fn both_sides_change_different_lines_and_both_changes_are_there() {
        let wiki = BASE.replace("Too many bins.", "Far too many bins in the yard.");
        let new = BASE.replace(
            "Nothing yet.",
            "A party in June.\n\n➡️ Cara: invite the neighbours",
        );
        let r = m(BASE, BASE, &new, &wiki);
        assert!(
            r.text.contains("Far too many bins in the yard."),
            "{}",
            r.text
        );
        assert!(r
            .text
            .contains("A party in June.\n\n➡️ Cara: invite the neighbours"));
        assert!(!r.text.contains("Nothing yet."));
        assert!(r.skipped.is_empty());
        assert!(r.ahead, "the wiki has a line the message has not");
    }

    #[test]
    fn a_line_changed_on_both_sides_stays_the_wikis_and_is_said() {
        let wiki = BASE.replace("Yellow ones", "Yellow ones, two of them");
        let new = BASE.replace("Yellow ones", "Blue ones");
        let r = m(BASE, BASE, &new, &wiki);
        assert_eq!(r.text, wiki, "nothing a person wrote is replaced");
        assert_eq!(r.skipped, ["✅ Blue ones"]);
        assert!(r.ahead);
    }

    #[test]
    fn a_line_deleted_in_the_message_goes_unless_the_wiki_changed_it() {
        let new = BASE.replace("\n\n➡️ Ben: order them", "");
        let r = m(BASE, BASE, &new, BASE);
        assert_eq!(r.text, new);
        let wiki = BASE.replace("Ben: order them", "Ben and Dan: order them by Friday");
        // changed in the wiki: it stays as the wiki has it (nothing of the message is missing)
        let r = m(BASE, BASE, &new, &wiki);
        assert_eq!(r.text, wiki);
        assert!(r.skipped.is_empty() && r.ahead);
    }

    #[test]
    fn new_lines_go_where_they_stand_in_the_message() {
        let new = BASE.replace("## Garden", "❓ Who pays?\n\n## Garden");
        let wiki = BASE.replace("➡️ Ben: order them", "➡️ Ben: order them (done)");
        // the line they follow was changed in the wiki: before the next one the wiki has
        let r = m(BASE, BASE, &new, &wiki);
        assert!(
            r.text
                .contains("➡️ Ben: order them (done)\n\n❓ Who pays?\n\n## Garden"),
            "{}",
            r.text
        );
        // at the very end, and into a section the wiki emptied
        let r = m(BASE, BASE, &format!("{BASE}\n\nMore."), BASE);
        assert!(r.text.ends_with("Nothing yet.\n\nMore."));
        let r = m(BASE, BASE, &format!("{BASE}\n\nMore."), "");
        assert_eq!(r.text, "More.");
    }

    #[test]
    fn lines_people_added_in_the_wiki_stay_through_every_edit() {
        let wiki = format!(
            "Added on top.\n\n{}\n\nAdded below.",
            BASE.replace("Too many bins.", "Too many bins.\n\nA note between.")
        );
        let mut state = pairs(BASE, BASE);
        let mut base = BASE.to_owned();
        let mut wiki = wiki;
        for (old, new) in [
            ("Yellow ones", "Blue ones"),
            ("## Garden", "## The garden"),
            ("Nothing yet.", "A party."),
        ] {
            let next = base.replace(old, new);
            let r = merge(&state, &next, &wiki);
            assert!(r.skipped.is_empty(), "{:?}", r.skipped);
            assert!(r.ahead);
            for kept in ["Added on top.", "A note between.", "Added below.", new] {
                assert!(r.text.contains(kept), "{kept}: {}", r.text);
            }
            assert!(!r.text.contains(old), "{old}: {}", r.text);
            // (the fake of Outline: what was written is what is kept)
            state = r.pairs(&r.text);
            wiki = r.text;
            base = next;
        }
    }

    #[test]
    fn a_line_only_outline_rewrote_is_still_the_bots_and_a_changed_mark_is_a_persons() {
        let base = "✅ Yellow ones\n- [ ] Ben: order them (2 boxes)\nA note: *soon*";
        // Outline writes the page anew: escapes, list marks, spacing
        let outline = "✅ Yellow ones\n\n* [ ] Ben: order them \\(2 boxes\\)\n\nA note: _soon_";
        let new = base.replace("2 boxes", "3 boxes");
        let r = m(base, base, &new, outline);
        assert!(r.skipped.is_empty() && !r.ahead, "{r:?}");
        assert!(r.text.contains("3 boxes"));
        // a person turns the decision into a rejection, and ticks the box: theirs
        for (old, theirs) in [("✅ Yellow", "❌ Yellow"), ("- [ ] Ben", "- [x] Ben")] {
            let wiki = base.replace(old, theirs);
            let unchanged = m(base, base, base, &wiki);
            assert!(
                unchanged.ahead && !unchanged.changed,
                "{theirs}: {unchanged:?}"
            );
            let new = base
                .replace("Yellow ones", "Blue ones")
                .replace("order them", "buy them");
            let r = m(base, base, &new, &wiki);
            assert!(r.text.contains(theirs), "{theirs}: {}", r.text);
            assert_eq!(r.skipped.len(), 1, "{theirs}: {r:?}");
        }
    }

    #[test]
    fn a_number_a_person_corrected_by_its_separator_alone_is_theirs() {
        // "1,5" and "15", "1.12." and "11.2." have the same letters and digits: the
        // separators between digits count (Outline never writes them otherwise)
        for (bot, theirs) in [
            ("Beschluss: 1,5 € pro Monat", "Beschluss: 15 € pro Monat"),
            ("Aufgabe: Anna bis 1.12.", "Aufgabe: Anna bis 11.2."),
            ("Abstimmung 5:2:1", "Abstimmung 52:1"),
        ] {
            let base = format!("Minutes\n{bot}\nEnde");
            let wiki = base.replace(bot, theirs);
            let unchanged = m(&base, &base, &base, &wiki);
            assert!(unchanged.ahead, "{theirs}: {unchanged:?}");
            let new = base.replace(bot, &format!("{bot} (neu)"));
            let r = m(&base, &base, &new, &wiki);
            assert!(r.text.contains(theirs), "{theirs}: {}", r.text);
            assert_eq!(r.skipped.len(), 1, "{theirs}: {r:?}");
        }
        // what Outline does to a line is still nobody's change
        let base = "1. Punkt am 1.12.\nZeit: 10:30 - 12:00, 2*3 Tische";
        let outline = "1\\. Punkt am 1.12.\n\nZeit: 10:30 \\- 12:00, 2\\*3 Tische";
        let r = m(base, base, base, outline);
        assert!(!r.ahead && !r.changed, "{r:?}");
    }

    #[test]
    fn lines_changed_side_by_side_hold_up_only_their_own_change() {
        // two neighbouring lines edited in the message, one of them changed in the wiki
        let wiki = BASE.replace("✅ Yellow ones", "✅ Yellow ones, from May");
        let new = BASE
            .replace("✅ Yellow ones", "✅ Blue ones")
            .replace("➡️ Ben: order them", "➡️ Cara: order them");
        let r = m(BASE, BASE, &new, &wiki);
        assert_eq!(r.skipped, ["✅ Blue ones"]);
        assert!(
            r.text.contains("✅ Yellow ones, from May") && r.text.contains("➡️ Cara: order them")
        );
        assert!(!r.text.contains("Ben"), "{}", r.text);
    }

    #[test]
    fn the_same_change_again_changes_nothing() {
        let new = BASE.replace("Yellow ones", "Blue ones");
        let once = m(BASE, BASE, &new, BASE);
        // delivered again (the edit event twice, a retry after a crash)
        let again = merge(&once.pairs(&once.text), &new, &once.text);
        assert_eq!(again.text, once.text);
        assert!(!again.ahead && again.skipped.is_empty());
    }

    #[test]
    fn the_message_withdrawn_takes_its_lines_and_leaves_the_wikis() {
        let r = m(BASE, BASE, "", BASE);
        assert_eq!(r.text, "");
        let wiki = BASE.replace("Too many bins.", "Too many bins.\n\nA note by a person.");
        let r = m(BASE, BASE, "", &wiki);
        assert_eq!(r.text, "A note by a person.");
        assert!(r.ahead);
    }

    #[test]
    fn lines_outline_joined_or_split_are_found_by_their_words() {
        // the bot wrote three lines, Outline gave back four (a list after a paragraph)
        let base = "Present\n- a point\nThe end";
        let kept = "Present\n\n* a point\n\n\\\nThe end";
        let new = "Present\n- another point\nThe end";
        let r = m(base, kept, new, kept);
        assert_eq!(r.text, "Present\n\n- another point\n\n\\\nThe end");
        assert!(r.skipped.is_empty());
    }

    /// A small deterministic generator (the tests need no crate for it).
    struct Rng(u64);
    impl Rng {
        fn next(&mut self, n: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((self.0 >> 33) as usize) % n.max(1)
        }
    }

    fn edit(rng: &mut Rng, text: &[String], tag: &str, n: &mut usize) -> Vec<String> {
        let mut out = text.to_vec();
        for _ in 0..rng.next(4) {
            *n += 1;
            let line = format!("{tag} line {n}");
            match rng.next(3) {
                0 if !out.is_empty() => {
                    let i = rng.next(out.len());
                    out[i] = line;
                }
                1 if !out.is_empty() => {
                    let i = rng.next(out.len());
                    out.remove(i);
                }
                _ => {
                    let i = rng.next(out.len() + 1);
                    out.insert(i, line);
                }
            }
        }
        out
    }

    #[test]
    fn long_minutes_are_merged_in_linear_time_and_memory() {
        // 30 000 short lines (a message of 64 KB): a full table would be 3.6 GB
        let base: Vec<String> = (0..30_000).map(|i| format!("l{i}")).collect();
        let base = base.join("\n");
        let wiki = base.replace("l15000\n", "l15000 by a person\n");
        let new = base.replace("l20000\n", "l20000 edited\n");
        let r = m(&base, &base, &new, &wiki);
        assert!(r.text.contains("l15000 by a person") && r.text.contains("l20000 edited"));
        assert!(r.skipped.is_empty() && r.ahead);
        // both sides rewrote everything: nothing matches beyond the table, nothing is lost
        let wiki: String = base.replace('l', "w");
        let new: String = base.replace('l', "n");
        let r = m(&base, &base, &new, &wiki);
        assert!(r.text.contains("w123\n") && !r.text.contains("l123\n"));
    }

    /// Outline's Markdown of a section the bot wrote: other list marks, escapes, an empty
    /// line between paragraphs (the words stay).
    fn outline(text: &str) -> String {
        let out: Vec<String> = (text.lines())
            .filter(|l| !l.trim().is_empty())
            .map(|l| {
                let l = match l.strip_prefix("- ") {
                    Some(rest) => format!("* {rest}"),
                    None => l.to_owned(),
                };
                l.replace(':', "\\:")
                    .replace('(', "\\(")
                    .replace(')', "\\)")
            })
            .collect();
        out.join("\n\n")
    }

    /// As [`random_edits_on_both_sides_lose_nothing`], with lines the message has several
    /// times and with Outline rewriting every text the bot writes: a person's lines are
    /// never lost, nothing is made up, a retry changes nothing, and a section nobody touched
    /// reads as the message.
    #[test]
    fn random_edits_with_repeated_lines_and_outlines_markdown_lose_nothing() {
        const COMMON: [&str; 4] = ["- ja", "- ja", "Beschluss: (vertagt)", "- nein"];
        for seed in 0..400u64 {
            let mut rng = Rng(seed * 104_729 + 7);
            let mut n = 0;
            let mut chat: Vec<String> = (0..rng.next(8))
                .map(|i| match rng.next(2) {
                    0 => COMMON[rng.next(COMMON.len())].to_owned(),
                    _ => format!("first {i}"),
                })
                .collect();
            let first = merge(&[], &chat.join("\n"), "");
            let mut wiki = outline(&first.text);
            let mut state = first.pairs(&wiki);
            let mut in_sync = true;
            for round in 0..6 {
                let before: Vec<String> = lines(&wiki).into_iter().map(|l| l.text).collect();
                let wiki_lines = edit(&mut rng, &before, "wiki", &mut n);
                let chat_before = chat.clone();
                chat = edit(&mut rng, &chat, "chat", &mut n);
                if rng.next(3) == 0 {
                    // the message repeats a line it has
                    let i = rng.next(chat.len() + 1);
                    chat.insert(i, COMMON[rng.next(COMMON.len())].to_owned());
                }
                let untouched = wiki_lines == before;
                wiki = wiki_lines.join("\n\n");
                let new = chat.join("\n");
                let r = merge(&state, &new, &wiki);
                let got: Vec<String> = lines(&r.text).into_iter().map(|l| l.text).collect();
                let tag = format!("seed {seed} round {round}");
                let people: Vec<&String> = wiki_lines
                    .iter()
                    .filter(|l| l.starts_with("wiki"))
                    .collect();
                let people_now: Vec<&String> =
                    got.iter().filter(|l| l.starts_with("wiki")).collect();
                assert_eq!(people_now, people, "{tag}");
                for l in &got {
                    assert!(
                        wiki_lines.contains(l) || chat.contains(l),
                        "{tag}: {l} made up"
                    );
                }
                let skipped: Vec<&str> = r.skipped.iter().flat_map(|s| s.lines()).collect();
                for c in chat.iter().filter(|c| c.starts_with("chat")) {
                    if !chat_before.contains(c) {
                        assert!(
                            got.contains(c) || skipped.contains(&c.as_str()),
                            "{tag}: {c} is nowhere"
                        );
                    }
                }
                if untouched && in_sync {
                    assert!(r.skipped.is_empty(), "{tag}: {:?}", r.skipped);
                    assert_eq!(
                        keys(&r.text),
                        keys(&new),
                        "{tag}: the section is the message"
                    );
                    assert!(!r.ahead, "{tag}");
                }
                if chat == chat_before {
                    assert!(!r.changed, "{tag}: the message did not change");
                }
                // written, given back in Outline's Markdown, merged again: nothing to do
                let back = outline(&r.text);
                let next = r.pairs(&back);
                let again = merge(&next, &new, &back);
                assert!(
                    !again.changed && again.skipped.is_empty(),
                    "{tag}: {again:?}"
                );
                assert_eq!(again.ahead, r.ahead, "{tag}");
                in_sync = !r.ahead;
                wiki = back;
                state = next;
            }
        }
    }

    /// Random edits on both sides, round after round: no line a person wrote in the wiki is
    /// ever lost or changed by the bot, every line of the message is in the section or said
    /// to be skipped, and a side that changed nothing costs nothing.
    #[test]
    fn random_edits_on_both_sides_lose_nothing() {
        for seed in 0..400u64 {
            let mut rng = Rng(seed * 7919 + 1);
            let mut n = 0;
            let mut chat: Vec<String> = (0..rng.next(8)).map(|i| format!("first {i}")).collect();
            let first = merge(&[], &chat.join("\n"), "");
            let mut wiki = first.text.clone();
            let mut state = first.pairs(&wiki);
            let mut in_sync = true;
            for _round in 0..6 {
                let before: Vec<String> = wiki.lines().map(str::to_owned).collect();
                let wiki_lines = edit(&mut rng, &before, "wiki", &mut n);
                let chat_before = chat.clone();
                chat = edit(&mut rng, &chat, "chat", &mut n);
                let untouched = wiki_lines == before;
                wiki = wiki_lines.join("\n");
                let new = chat.join("\n");
                let r = merge(&state, &new, &wiki);
                let got: Vec<&str> = r.text.lines().collect();
                // what people wrote in the wiki is all there, in its order
                let people: Vec<&str> = (wiki_lines.iter())
                    .filter(|l| l.starts_with("wiki"))
                    .map(String::as_str)
                    .collect();
                let people_now: Vec<&str> = got
                    .iter()
                    .copied()
                    .filter(|l| l.starts_with("wiki"))
                    .collect();
                assert_eq!(people_now, people, "seed {seed}");
                // the bot wrote nothing of its own: every line is the wiki's or the message's
                for l in &got {
                    assert!(
                        wiki_lines.iter().any(|w| w == l) || chat.iter().any(|c| c == l),
                        "seed {seed}: {l}"
                    );
                }
                // every line new in the message is there, or its change was skipped and said
                let skipped = r.skipped.join("\n");
                for c in chat.iter().filter(|c| !chat_before.contains(c)) {
                    let there = got.contains(&c.as_str());
                    assert!(
                        there || skipped.lines().any(|s| s == c),
                        "seed {seed}: {c} is nowhere"
                    );
                }
                // and nothing skipped is in the section
                for s in skipped.lines() {
                    assert!(!got.contains(&s), "seed {seed}: {s} skipped and written");
                }
                if untouched && in_sync {
                    // the section was the message and nobody touched it: it is the message
                    // again (a change skipped earlier stays a line the wiki has otherwise)
                    assert!(r.skipped.is_empty(), "seed {seed}: {:?}", r.skipped);
                    assert_eq!(r.text, new, "seed {seed}: the section is the message");
                    assert!(!r.ahead);
                }
                if chat == chat_before {
                    assert_eq!(r.text, wiki, "seed {seed}: the message did not change");
                }
                // once more with the same texts (a retry): nothing changes
                let next = r.pairs(&r.text);
                let again = merge(&next, &new, &r.text);
                assert_eq!(again.text, r.text, "seed {seed}: not idempotent");
                assert!(again.skipped.is_empty());
                in_sync = !r.ahead;
                wiki = r.text;
                state = next;
            }
        }
    }
}
