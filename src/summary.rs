//! The result of a plenum (docs/PLENUM-PAGES.md §16): the decisions its minutes record, for
//! the box at the top of the meeting's wiki page. The box is the only place it goes: it is
//! never posted into a room.
//!
//! Only what the minutes mark as decided is a decision here ([`crate::record`] reads them: a
//! word or a mark of a decision at a line's start, or a point under such a label), in the
//! words of the minutes and with the lines that belong to it (an amount, a condition, a
//! place, a limit). Nothing is a decision for what it sounds like, and what leaves a doubt
//! is left out: a result that misses a decision sends people to the minutes, one that names
//! a wrong one misleads them. No decision, no box.

use crate::record::{decides, Detail, Item, Kind, Record};

/// A decision, as the minutes have it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub kind: Kind,
    pub text: String,
    pub details: Vec<Detail>,
}

/// The decisions under one topic of the minutes (None: under none), in their order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub topic: Option<String>,
    pub decisions: Vec<Decision>,
}

/// A text for comparing: its letters and digits, lower case.
fn words(text: &str) -> String {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Words that leave a decision open: with one of them the minutes do not say that something
/// was decided ("Approved: pending vote", "Beschluss: vielleicht im Frühjahr"). They only
/// ever leave a line out of the result; the minutes keep it.
const OPEN: [&str; 22] = [
    "maybe",
    "perhaps",
    "possibly",
    "probably",
    "could",
    "might",
    "pending",
    "tbd",
    "unclear",
    "undecided",
    "vielleicht",
    "eventuell",
    "evtl",
    "ggf",
    "womöglich",
    "möglicherweise",
    "wahrscheinlich",
    "könnte",
    "könnten",
    "unklar",
    "unentschieden",
    "ausstehend",
];

/// The same in more than a word.
const OPEN_PHRASES: [&str; 6] = [
    "not yet",
    "to be decided",
    "to be discussed",
    "noch nicht",
    "noch offen",
    "noch zu klären",
];

/// Whether a decision's text leaves it open ([`OPEN`]), or is a question ("Decision: do we
/// buy one?" is what was to be decided).
fn is_open(text: &str) -> bool {
    let said = format!(" {} ", words(text));
    text.trim_end().ends_with(['?', '？'])
        || OPEN.iter().any(|w| said.contains(&format!(" {w} ")))
        || OPEN_PHRASES
            .iter()
            .any(|p| said.contains(&format!(" {p} ")))
}

/// Whether an item is a decision the minutes record beyond doubt: of a decision's kind,
/// marked as one in a sure way, not where the minutes tell what was said or what was before
/// ([`Item::aside`]), and not left open in its own words or in those of a line that belongs
/// to it ([`is_open`]).
fn is_recorded(item: &Item) -> bool {
    decides(item.kind)
        && item.explicit
        && !item.aside
        && !is_open(&item.text)
        && !item.details.iter().any(|d| is_open(&d.text))
}

/// The decisions of the minutes (`records`: the page's own text and its chat minutes, in the
/// order they are read), by topic. The same decision written twice is one; a text the
/// minutes have both as decided and as rejected is neither (they contradict themselves, and
/// which one holds is not the bot's to say).
pub fn decisions(records: &[&Record]) -> Vec<Group> {
    let recorded: Vec<&Item> = (records.iter())
        .flat_map(|r| r.items.iter())
        .filter(|i| is_recorded(i))
        .collect();
    let rejected = |i: &Item| i.kind == Kind::Rejected;
    let contradicted = |item: &Item| {
        (recorded.iter())
            .any(|o| rejected(o) != rejected(item) && words(&o.text) == words(&item.text))
    };
    let mut groups: Vec<Group> = Vec::new();
    let mut seen: Vec<(Kind, String)> = Vec::new();
    for item in recorded.iter().filter(|i| !contradicted(i)) {
        let key = (item.kind, words(&item.text));
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        let decision = Decision {
            kind: item.kind,
            text: item.text.clone(),
            details: item.details.clone(),
        };
        match groups.iter_mut().find(|g| g.topic == item.topic) {
            Some(group) => group.decisions.push(decision),
            None => groups.push(Group {
                topic: item.topic.clone(),
                decisions: vec![decision],
            }),
        }
    }
    groups
}

/// How a decision's line starts in the box.
fn lead(kind: Kind) -> &'static str {
    match kind {
        Kind::Compromise => "🤝 Compromise: ",
        Kind::Rejected => "❌ Rejected: ",
        _ => "✅ ",
    }
}

/// The result box for the page (Outline's Markdown: a notice), or None without a decision.
/// Every word of the minutes in it is text ([`crate::page::literal`]): nothing from them is
/// formatting, a link or a mention.
pub fn result_box(groups: &[Group]) -> Option<String> {
    if groups.is_empty() {
        return None;
    }
    let literal = crate::page::literal;
    let mut text = format!(":::success\n**{}**\n", crate::page::BOX_TITLE);
    for group in groups {
        if let Some(topic) = &group.topic {
            text.push_str(&format!("\n**{}**\n", literal(topic)));
        }
        text.push('\n');
        for d in &group.decisions {
            text.push_str(&format!("- {}{}\n", lead(d.kind), literal(&d.text)));
            for detail in &d.details {
                let pad = "  ".repeat(detail.level.min(4));
                text.push_str(&format!("{pad}- {}\n", literal(&detail.text)));
            }
        }
    }
    text.push_str(":::");
    Some(text)
}

#[cfg(test)]
mod tests;
