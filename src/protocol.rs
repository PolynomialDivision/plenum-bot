//! The protocol (the minutes) as Markdown: the template, agenda items from the chat, and what
//! is read back at the end (decisions and tasks). Pure text functions; Outline stores Markdown
//! and gives it back in its own spelling (`*` for bullets, `- [ ]` for checkboxes).

use crate::{
    config::{Plenum, Publication},
    schedule::{describe_day, describe_meeting, MeetingKey},
    state::{Carried, Top},
};
use mxbot_common::matrix_sdk::ruma::OwnedUserId;

/// The line agenda items from the chat are put above. It is plain text on purpose: Outline
/// keeps it exactly as it is, while formatting would come back in another spelling.
pub const TOP_MARKER: &str = "➕ New items from the chat (!top) go here.";

/// The template a plenum starts with when its collection has none (`<Name>: Template`). The
/// placeholders in double braces are filled in for every meeting. One page per meeting is its
/// preparation and its minutes (docs/PLENUM-PAGES.md §4.2): each topic a heading under
/// "Topics", what it is about below "Background", what came of it below "Outcome".
pub const DEFAULT_TEMPLATE: &str = "\
**{{plenum}}** · {{weekday}}, {{date}}, {{time}}

➕ The bot writes the result here after the plenum (please leave this line).

## Topics

:::info
- **A new topic:** type ### and a space, then its title (or the small heading from the + menu).
- Below it **Background**: what it is about and what should come of it (information, a discussion or a decision).
- Below that **Outcome**, at the plenum, a line each: ✅ decided · ❌ rejected · 🤝 compromise · ⏳ postponed · ➡️ task (who: what) · ❓ open question · ℹ️ information. Words work too: Decision: … · ToDo: … · Postponed: …
- A topic with nothing below Outcome comes onto the next page. Not needed any more? Delete it.
- From the chat: !top and your topic.
:::

➕ Topics from the chat are added above this line (please leave it).

## Tasks

A task is a checklist item (type [] and a space) or a line with ➡️: who does what by when; \
type @ and pick the person, Outline shows them a notice. What stays open comes onto the next page.

{{open_tasks}}
";

/// The fill-in template for minutes posted in the chat (CHAT-MINUTES.md §9): "<Name>: Chat template" in
/// the wiki starts with it, in a code block so its lines stay lines. Every word of it is a
/// keyword or a label `minutes::read` knows (a German one too, after an edit). Its shape is
/// the one the house writes its minutes in: a heading for each topic, below it what it is
/// about and, after "Outcome", a line for each result with its marker.
pub const DEFAULT_CHAT_TEMPLATE: &str = "\
# Minutes {{plenum}} {{date}}

## {{n}}. {{topic}}

**Background**

**Outcome**

## Next Plenum – Agenda
-

## Done
{{open_tasks}}";

/// A topic's title in the chat template. The lines from the one that has it to the next
/// heading, rule or placeholder are a topic's block: written once for each topic of the open
/// page, `{{n}}` its number (once, without a title, when there is no topic to name).
pub const TOPIC_PLACEHOLDER: &str = "{{topic}}";

/// The markers of a line of minutes, for the people who write them (the template's help).
pub const MARKERS_HELP: &str = "✅ decided · ❌ rejected · 🤝 compromise · ⏳ postponed · ➡️ task (who: what) · ❓ open question · ℹ️ information";

/// The chat template's document: what it is for, and the template in a code block.
pub fn chat_template_doc_text() -> String {
    format!(
        "The template the bot posts in the room before each meeting (and on `!minutes \
         template`): people copy it, fill it in and post it as the minutes. Below a topic's \
         \"Outcome\" a line each: {MARKERS_HELP}. A template posted back unfilled is not taken. \
         Change the text in the box below as you like (another language, other labels: see \
         docs/CHAT-MINUTES.md of the bot). The lines from the one with {{{{topic}}}} to the next \
         heading are written once for each topic of the open page ({{{{n}}}} is its number); \
         keep {{{{open_tasks}}}} where the open tasks go (topics and tasks for meetings shared \
         in full only).\n\n```\n{DEFAULT_CHAT_TEMPLATE}\n```\n"
    )
}

/// The template in the chat template's document: its first code block, else its text.
pub fn chat_template_of(doc: &str) -> String {
    let mut inside = false;
    let mut lines: Vec<&str> = Vec::new();
    for line in doc.lines() {
        if line.trim_start().starts_with("```") {
            if inside {
                return lines.join("\n");
            }
            inside = true;
            continue;
        }
        if inside {
            lines.push(line);
        }
    }
    crate::page::lines(doc).join("\n")
}

/// The chat template for one meeting: the placeholders filled in; `topics` (the open page's
/// topic titles) and `tasks` (the open tasks) only for a meeting shared in full, else left out.
pub fn render_chat_template(
    template: &str,
    plenum: &Plenum,
    key: MeetingKey,
    topics: &[String],
    tasks: &[String],
) -> String {
    let date = key.0.date();
    let template = topic_blocks(template, topics);
    let topics: Vec<String> = topics.iter().map(|t| format!("## {t}")).collect();
    let tasks: Vec<String> = tasks.iter().map(|t| format!("- [ ] {t}")).collect();
    let mut text = template
        .replace("{{plenum}}", &plenum.name)
        .replace("{{weekday}}", &date.format("%A").to_string())
        .replace("{{date}}", &date.format("%-d %B %Y").to_string())
        .replace("{{time}}", &key.0.format("%H:%M").to_string())
        .replace("{{iso_date}}", &date.format("%Y-%m-%d").to_string())
        .replace("{{topics}}", &topics.join("\n\n"))
        .replace(OPEN_TASKS_PLACEHOLDER, &tasks.join("\n"));
    while text.contains("\n\n\n") {
        text = text.replace("\n\n\n", "\n\n");
    }
    text.trim().to_owned()
}

/// The template with its topic block ([`TOPIC_PLACEHOLDER`]) written once for each of
/// `topics`; a template without one as it is.
fn topic_blocks(template: &str, topics: &[String]) -> String {
    let lines: Vec<&str> = template.lines().collect();
    let Some(from) = lines.iter().position(|l| l.contains(TOPIC_PLACEHOLDER)) else {
        return template.to_owned();
    };
    let ends = |l: &str| l.starts_with('#') || l.contains("{{") || crate::page::is_rule(l);
    let to = (from + 1..lines.len())
        .find(|&i| ends(lines[i]))
        .unwrap_or(lines.len());
    let block = lines[from..to].join("\n");
    let block = block.trim_end();
    let one = |n: usize, title: &str| -> String {
        (block.replace("{{n}}", &n.to_string()))
            .replace(TOPIC_PLACEHOLDER, title)
            .lines()
            .map(str::trim_end)
            .collect::<Vec<_>>()
            .join("\n")
    };
    let blocks: Vec<String> = if topics.is_empty() {
        vec![one(1, "")]
    } else {
        (topics.iter().enumerate())
            .map(|(i, t)| one(i + 1, t))
            .collect()
    };
    let mut out: Vec<String> = lines[..from].iter().map(|l| (*l).to_owned()).collect();
    out.push(blocks.join("\n\n"));
    out.push(String::new());
    out.extend(lines[to..].iter().map(|l| (*l).to_owned()));
    out.join("\n")
}

/// Where the open tasks of the last protocol go in a template; a template without it gets
/// them at its end, under [`OPEN_TASKS_HEADING`].
pub const OPEN_TASKS_PLACEHOLDER: &str = "{{open_tasks}}";

pub const OPEN_TASKS_HEADING: &str = "### Open tasks from the last plenum";

/// The labels of decision and task lines (any case; "Beschluss" for a template in German).
const DECISION_LABEL: &str = "decision";
/// Both labels of a decision line ("Beschluss" for a template in German).
pub(crate) const DECISION_LABELS: [&str; 2] = [DECISION_LABEL, "beschluss"];
const TASK_LABEL: &str = "task";

/// The open tasks as a checklist (each with the day it comes from): ticked off they are done,
/// left open they come along to the next protocol again.
pub fn open_tasks_block(tasks: &[Carried]) -> String {
    if tasks.is_empty() {
        return String::new();
    }
    let mut block = format!("{OPEN_TASKS_HEADING}\n\n");
    for t in tasks {
        // a mention stays whole: on the page it is still the person
        let text = outside_mentions(&t.text, |s| s.replace('[', "(").replace(']', ")"));
        // a task open for a second time keeps its first day
        if text.trim_end().ends_with(')') && text.contains("(since ") {
            block.push_str(&format!("- [ ] {text}\n"));
        } else {
            block.push_str(&format!("- [ ] {text} (since {})\n", describe_day(t.date)));
        }
    }
    block
}

/// Fill in a template for one meeting, with the open tasks of the last protocol.
pub fn render_template(
    template: &str,
    plenum: &Plenum,
    key: MeetingKey,
    tasks: &[Carried],
) -> String {
    let date = key.0.date();
    let time = key.0.format("%H:%M").to_string();
    let tasks_block = open_tasks_block(tasks);
    let mut text = template
        .replace("{{plenum}}", &plenum.name)
        .replace("{{weekday}}", &date.format("%A").to_string())
        .replace("{{date}}", &date.format("%-d %B %Y").to_string())
        .replace("{{time}}", &time)
        .replace("{{iso_date}}", &date.format("%Y-%m-%d").to_string());
    if text.contains(OPEN_TASKS_PLACEHOLDER) {
        text = text.replace(OPEN_TASKS_PLACEHOLDER, tasks_block.trim_end());
        // an empty placeholder leaves no blank lines behind
        while text.contains("\n\n\n") {
            text = text.replace("\n\n\n", "\n\n");
        }
    } else if !tasks_block.is_empty() {
        text = format!("{}\n\n{tasks_block}", text.trim_end());
    }
    text
}

/// The `{{…}}` left in a filled-in template: placeholders the bot does not know (a typo, or
/// the German ones of before 2026-10-22).
pub fn placeholders(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find("{{") {
        let Some(j) = rest[i..].find("}}") else {
            break;
        };
        let p = &rest[i..i + j + 2];
        if !out.iter().any(|o| o == p) {
            out.push(p.to_owned());
        }
        rest = &rest[i + j + 2..];
    }
    out
}

/// The protocol's title: "House plenum 2026-11-01" (sorts and searches well).
pub fn title(plenum: &Plenum, key: MeetingKey) -> String {
    format!("{} {}", plenum.name, key.0.format("%Y-%m-%d"))
}

/// The heading the bot puts chat items under when a protocol has neither the marker nor an
/// agenda section. Counts as agenda for [`extract`].
pub const CHAT_ITEMS_HEADING: &str = "## New items from the chat";

/// One agenda item as a Markdown list line, from the chat: one line, no list or heading
/// syntax of its own, at most 300 characters. Brackets become parentheses (Outline would
/// turn a `[ ]` into a checkbox, an open task at the end), and an item that starts like a
/// decision or a task is marked as an item, so `!top Decision: …` decides nothing.
pub fn top_line(top: &Top) -> String {
    let mut text: String = top
        .text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('[', "(")
        .replace(']', ")")
        .trim_start_matches(['#', '>', '*', '-', '+', '|', '_'])
        .trim()
        .chars()
        .take(300)
        .collect();
    if text.is_empty() {
        text = "…".to_owned();
    }
    if [DECISION_LABELS[0], DECISION_LABELS[1], TASK_LABEL]
        .iter()
        .any(|label| after_label(&text, label).is_some())
    {
        text = format!("Item: {text}");
    }
    // the name too: a display name like "[x](url)" would be a link in the minutes
    let by = top.by.replace('[', "(").replace(']', ")");
    format!("* {text} ({by})")
}

/// The text Outline gives back may escape characters (`c\\*d`): compare without escapes.
pub fn contains_line(markdown: &str, line: &str) -> bool {
    markdown.replace('\\', "").contains(&line.replace('\\', ""))
}

/// The protocol with `line` added to the agenda: right after the last list item above the
/// marker (so it continues that list), or above the marker; without a marker at the end of
/// the agenda section; without that section in a new one at the end.
pub fn insert_top(markdown: &str, line: &str) -> String {
    let lines: Vec<&str> = markdown.lines().collect();
    let mut out: Vec<String> = lines.iter().map(|l| (*l).to_owned()).collect();
    if let Some(marker) = lines.iter().position(|l| l.trim() == TOP_MARKER) {
        let before = lines[..marker].iter().rposition(|l| !l.trim().is_empty());
        match before {
            Some(i) if is_list_item(lines[i]) => out.insert(i + 1, line.to_owned()),
            _ => {
                out.insert(marker, String::new());
                out.insert(marker, line.to_owned());
            }
        }
        return join(out, markdown);
    }
    if let Some(heading) = lines.iter().position(|l| is_agenda_heading(l)) {
        let end = lines[heading + 1..]
            .iter()
            .position(|l| l.trim_start().starts_with('#'))
            .map(|i| heading + 1 + i)
            .unwrap_or(lines.len());
        let last = lines[heading + 1..end]
            .iter()
            .rposition(|l| !l.trim().is_empty())
            .map(|i| heading + 1 + i);
        match last {
            Some(i) if is_list_item(lines[i]) => out.insert(i + 1, line.to_owned()),
            Some(i) => {
                out.insert(i + 1, line.to_owned());
                out.insert(i + 1, String::new());
            }
            None => {
                out.insert(heading + 1, line.to_owned());
                out.insert(heading + 1, String::new());
            }
        }
        return join(out, markdown);
    }
    let mut text = markdown.trim_end().to_owned();
    text.push_str("\n\n## Agenda\n\n");
    text.push_str(line);
    text.push('\n');
    text
}

fn join(lines: Vec<String>, original: &str) -> String {
    let mut text = lines.join("\n");
    if original.ends_with('\n') {
        text.push('\n');
    }
    text
}

fn is_list_item(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("* ") || t.starts_with("- ") || t.starts_with("+ ") || {
        let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
        digits > 0 && t[digits..].starts_with(". ")
    }
}

/// A heading of the agenda or of the chat items.
pub fn is_agenda_heading(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with('#') && {
        let title = t.trim_start_matches('#').trim().to_lowercase();
        ["agenda", "new items from the chat"]
            .iter()
            .any(|h| title.starts_with(h))
    }
}

/// What a finished protocol says.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outcome {
    pub decisions: Vec<String>,
    /// Open checklist items (and lines starting with "Task:").
    pub tasks: Vec<String>,
}

/// Decisions are lines that start with "Decision:" (also bold, also as a list item); tasks
/// are open checklist items and lines that start with "Task:". Empty ones are left out, and so is the agenda: what is put on it (also
/// from the chat) is no decision yet.
pub fn extract(markdown: &str) -> Outcome {
    let mut out = Outcome::default();
    let mut agenda = false;
    let mut sections = crate::page::Sections::default();
    // the result box repeats the decisions; a Shift-Enter break splits a line, and what follows
    // it belongs to the decision or task it continues
    let lines = joined_lines(&crate::page::without_box(markdown));
    // (a topic's heading is its title, also one that reads like a label: `page::topics`;
    // what stands above a topic's result label is what it is about)
    let places = crate::page::places(&lines);
    for (i, raw) in lines.iter().enumerate() {
        let line = raw.trim();
        // (the points of a list under "Decisions:", "Tasks:")
        if places.end == Some(i) {
            sections.end();
        }
        let listed = if places.heads[i] {
            sections.topic();
            None
        } else if places.about[i] {
            sections.skip();
            None
        } else {
            sections.feed(raw)
        };
        if line.starts_with('#') {
            // (a topic named "Agenda for the party", or a part of a topic, is read as
            // `page::topics` reads it: the agenda the bot writes to is outside the topics)
            agenda = is_agenda_heading(line) && !places.inside(i);
            continue;
        }
        if agenda {
            continue;
        }
        let (checkbox, rest) = strip_list_marker(line);
        let rest = rest.trim();
        // also right after "Result:" ("Result: Decision: we buy one")
        if let Some(text) = crate::page::decision_in(rest) {
            out.decisions.push(text);
            continue;
        }
        if DECISION_LABELS
            .iter()
            .any(|label| after_label(rest, label).is_some())
        {
            continue;
        }
        if let Some(text) = after_label(rest, TASK_LABEL) {
            if !text.is_empty() && checkbox != Some(true) {
                out.tasks.push(text);
            }
            continue;
        }
        // "➡️ Ben: asks the landlord", "ToDo: Ben asks the landlord" (a ticked box is done)
        if let Some((crate::record::Kind::Task, text)) = crate::record::line_item(rest) {
            if checkbox != Some(true) {
                out.tasks.push(clean(&text));
            }
            continue;
        }
        match listed {
            Some((crate::record::Kind::Task, text)) => {
                out.tasks.push(text);
                continue;
            }
            Some((kind, text)) => {
                if let Some(decision) = crate::page::as_decision(kind, &text) {
                    out.decisions.push(decision);
                }
                continue;
            }
            None => {}
        }
        if checkbox == Some(false) {
            let text = clean(rest);
            if !text.is_empty() {
                out.tasks.push(text);
            }
        }
    }
    out
}

/// The page's lines ([`crate::page::lines`]), with the pieces after a Shift-Enter break joined
/// back onto a decision or task line they continue.
pub(crate) fn joined_lines(markdown: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in markdown.lines() {
        // (an empty line stays one: `page::topics` reads these lines too)
        let pieces = match raw.is_empty() {
            true => vec![String::new()],
            false => crate::page::lines(raw),
        };
        let mut joining = false;
        // the line before is a label of items alone ("Tasks:", "**Decisions**")
        let mut alone = false;
        for piece in pieces {
            let (checkbox, rest) = strip_list_marker(piece.trim());
            // (a point after a label alone is a point of its list, no part of the label:
            // "Aufgaben:" Shift-Enter "* Ben bestellt")
            let point = rest.len() != piece.trim().len();
            // (a label alone starts a line of its own; what follows the label of what a topic
            // is about or of its result is no part of it, as what follows "Task:" is)
            let heads = crate::record::heads(rest.trim());
            let label = matches!(
                heads,
                Some(
                    crate::record::Heads::Other
                        | crate::record::Heads::Background
                        | crate::record::Heads::Outcome
                )
            );
            let starts = checkbox.is_some()
                || piece.trim_start().starts_with('#')
                || after_label(rest.trim(), TASK_LABEL).is_some()
                || crate::page::decision_in(&piece).is_some()
                || heads.is_some()
                || crate::record::line_item(rest.trim()).is_some();
            match out.last_mut() {
                Some(last)
                    if joining && !starts && !piece.trim().is_empty() && !(alone && point) =>
                {
                    last.push(' ');
                    last.push_str(piece.trim());
                }
                _ => {
                    joining = starts && !label;
                    alone = matches!(heads, Some(crate::record::Heads::Items(_)));
                    out.push(piece);
                }
            }
        }
    }
    out
}

/// `(checkbox, rest)`: `Some(done)` for a checklist item, `None` otherwise; `rest` is the
/// line without its list marker.
pub(crate) fn strip_list_marker(line: &str) -> (Option<bool>, &str) {
    let mut rest = line;
    for marker in ["* ", "- ", "+ "] {
        if let Some(r) = rest.strip_prefix(marker) {
            rest = r;
            break;
        }
    }
    if rest.len() == line.len() {
        let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits > 0 && rest[digits..].starts_with(". ") {
            rest = &rest[digits + 2..];
        }
    }
    for (box_, done) in [("[ ] ", false), ("[x] ", true), ("[X] ", true)] {
        if let Some(r) = rest.strip_prefix(box_) {
            return (Some(done), r);
        }
    }
    if rest == "[ ]" {
        return (Some(false), "");
    }
    (None, rest)
}

/// The text after "<label>:" at the start of `line` (any case, the label maybe in ** or _),
/// cleaned of emphasis.
pub(crate) fn after_label(line: &str, label: &str) -> Option<String> {
    let plain = line.trim_start_matches(['*', '_']);
    if !plain
        .get(..label.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(label))
    {
        return None;
    }
    let after = &plain[label.len()..];
    let after = after.trim_start_matches(['*', '_']);
    let after = after.strip_prefix(':')?;
    let after = after.trim_start_matches(['*', '_']);
    Some(clean(after))
}

/// Without emphasis markers and Outline's escapes, trimmed.
pub(crate) fn clean(text: &str) -> String {
    let mut s = text.replace("**", "").replace("__", "");
    s = s.replace("\\", "");
    s.trim().trim_matches(['*', '_']).trim().to_owned()
}

/// The block for the plenum's decision list.
pub fn decisions_block(title: &str, link: &str, decisions: &[String]) -> String {
    let mut block = format!("### [{title}]({link})\n\n");
    for d in decisions {
        // Outline reads appended Markdown: a literal "[ ]" would become a checkbox.
        let d = plain_mentions(d).replace('[', "\\[").replace(']', "\\]");
        block.push_str(&format!("* {d}\n"));
    }
    block
}

pub fn decisions_doc_text(plenum: &Plenum) -> String {
    format!(
        "The decisions from the minutes of {}, newest at the bottom. \
         The bot adds them after every plenum.\n",
        plenum.name
    )
}

pub fn rules_doc_text(plenum: &Plenum) -> String {
    format!(
        "What applies in {} right now: agreements, schedules, who does what. You keep this \
         page yourselves. When a decision changes something, it goes here; the minutes stay \
         as they were.\n",
        plenum.name
    )
}

pub fn protocols_doc_text(plenum: &Plenum) -> String {
    format!(
        "The minutes of every meeting of {} are the pages inside this one: open the arrow \
         next to it in the sidebar. The bot makes a new one before each meeting.\n",
        plenum.name
    )
}

/// An example of finished minutes (the page `<Name>: Example minutes`): how the template
/// looks once a meeting was written down. Never read for decisions or tasks.
pub fn example_doc_text(plenum: &Plenum) -> String {
    format!(
        "_An example of finished minutes, to copy from. The real ones are under “{protocols}”; \
         the bot makes them from the template before each meeting._

**{name}** · Sunday, 1 November 2026, 19:00

:::success
**Result of the plenum** (filled in by the bot when the minutes were closed)

- ✅ Bins in the yard: we ask the landlord for a second yellow bin.
- ✅ Compost bin: we buy the compost bin from the house cash box.
- ⏭️ On the next page: Bike cellar (not reached)
- 📌 Tasks: Ben: write to the landlord about the second bin by Friday; Cara: buy the compost bin by next Sunday
:::

## Topics

### Bins in the yard

**Background**

The yellow bin is often full by Thursday. A second one would fit next to the door. Goal: a decision.

- Dan: or we flatten the boxes better?

**Outcome**

A second one is needed all the same.

✅ Approved: we ask the landlord for a second yellow bin.

➡️ ToDo: Ben: write to the landlord about the second bin by Friday

### Compost bin

**Background**

Cara found one for 40 €. Proposal: we buy it from the house cash box.

**Outcome**

Everyone agrees, Dan would rather have a bigger one next year.

Decision: we buy the compost bin from the house cash box.

- [ ] Cara: buy the compost bin by next Sunday

### Bike cellar

**From:** Anna (from the chat)

**Background**

It is too full; old bikes could go. Goal: a discussion.

**Outcome**

## Tasks

- [x] Dan: put up the new cleaning rota

_The result box at the top is what the bot wrote when the minutes were closed. The lines \
starting with ✅ or with “Decision:” went into the list of decisions (other words work too: \
“Approved:”, “Beschluss:”). “Bike cellar” has nothing below “Outcome”: it came onto the next \
page by itself. Ben's task (a line with ➡️) and Cara's (a checklist item) are still open, so \
they come along too; Dan's is ticked off and done._
",
        name = plenum.name,
        protocols = plenum.protocols_title(),
    )
}

/// What the overview links to.
pub struct OverviewLinks<'a> {
    pub rules: &'a str,
    pub decisions: &'a str,
    pub protocols: &'a str,
    pub template: &'a str,
    /// The example of finished minutes, once the area has it.
    pub example: Option<&'a str>,
    /// The calendars in Nextcloud (where the dates are kept), if known.
    pub calendar: Option<&'a str>,
}

/// "1 day", "3 days"
fn days(n: u32) -> String {
    if n == 1 {
        "1 day".to_owned()
    } else {
        format!("{n} days")
    }
}

/// When a meeting's page opens, for people ("the day after the meeting before, …").
pub fn page_opens(plenum: &Plenum) -> String {
    match plenum.page_after_days {
        Some(0) => "as soon as the meeting before is over (its minutes closed)".to_owned(),
        Some(1) => "the day after the meeting before, once its minutes are closed".to_owned(),
        Some(n) => format!("{n} days after the meeting before, once its minutes are closed"),
        None => format!(
            "{} before it, once the meeting before is over",
            days(plenum.prepare_days)
        ),
    }
}

/// "1 hour", "12 hours"
fn hours(n: u32) -> String {
    if n == 1 {
        "1 hour".to_owned()
    } else {
        format!("{n} hours")
    }
}

/// The overview page the bot keeps (it overwrites it whenever something changes): the next
/// dates with their agendas, how to bring in a topic, open tasks, the latest decisions, links.
pub fn overview_text(
    plenum: &Plenum,
    next: &[(MeetingKey, Option<String>, Publication)],
    tasks: &[Carried],
    decisions: &[Carried],
    links: &OverviewLinks<'_>,
) -> String {
    let esc = |s: &str| plain_mentions(s).replace('[', "\\[").replace(']', "\\]");
    let mut t = format!(
        "_The plenum bot rewrites this page whenever something changes. What applies is in \
         the [rules]({}); your own texts belong there._\n\n## Next meetings\n\n",
        links.rules
    );
    if next.is_empty() {
        t.push_str("No meeting planned.\n");
    }
    for (key, protocol, publication) in next {
        let chat = match publication {
            Publication::Full => "",
            Publication::Link => " · in the chat only the link",
            Publication::Confidential => " · confidential: nothing of it in the chat",
        };
        match protocol {
            Some(link) => t.push_str(&format!(
                "* {}: [its page]({link}), for topics and minutes{chat}\n",
                describe_meeting(*key)
            )),
            None => t.push_str(&format!(
                "* {} (its page opens {}){chat}\n",
                describe_meeting(*key),
                page_opens(plenum)
            )),
        }
    }
    let calendar = match links.calendar {
        Some(c) => format!("[“{}” in Nextcloud]({c})", plenum.name),
        None => format!("“{}” in Nextcloud", plenum.name),
    };
    t.push_str(&format!(
        "\nThe meetings are in the calendar {calendar}: add, move or cancel them there, or \
         make a series. This page, the agendas and the reminders follow it.\n"
    ));
    t.push_str(
        "\n## Bringing in a topic\n\nOpen the next meeting's page above and add a heading \
         with your topic under \"Topics\", with a few lines below it: what it is about and what \
         should come of it. Or write `!top <topic>` in the plenum's chat (the first line is the \
         title, the next ones what it is about), or reply to a message with `!top`; the bot \
         puts it on the page.\n",
    );
    t.push_str(&format!(
        "\n## How the minutes work\n\n\
         1. **Before the meeting.** The bot opens its page from the [template]({template}) \
         {before}. Everyone adds topics and \
         prepares them there: what it is about, a proposal, arguments as points with your name.\n\
         2. **During the meeting.** The page is the working copy: under each topic, what came \
         of it goes below \"Outcome\", a line for each result.\n\
         3. **Decisions.** Start a line with ✅, or with the word `Decision` and a colon \
         (`Approved:`, `Beschluss:` and the like work too), then what was decided, for example \
         `Decision: the bins go out on Sunday evening`. After the meeting every such line goes \
         into the [list of decisions]({decisions}).\n\
         4. **Tasks.** Make them a checklist: type `[]` and a space at the start of a line, \
         then who does what by when, for example `@Anna: order the compost bin by Friday` \
         (type `@` and pick the person: the wiki tells them); a line that starts with ➡️ or \
         with `ToDo:` is a task too. A task that is not ticked off \
         comes along to the next page and shows here under \"Open tasks\"; tick it off when it \
         is done.\n\
         5. **After the meeting.** {after} after its end (or at once when someone writes \
         `!minutes done` in the chat), the bot closes the page: a short result at its top, the \
         decisions into the list. A topic whose result stayed empty comes onto the next page \
         by itself.\n\
         6. **The chat.** Depending on the plenum's settings (`!plenum settings`) the bot posts \
         only the link to each new page, or also a reminder and a summary. `!minutes \
         confidential` keeps everything from a meeting's page out of the chat, `!minutes link` \
         gives only the link; `!minutes full` the summary again (`!minutes confidential 14.11.` \
         for another day).\n",
        before = page_opens(plenum),
        after = hours(plenum.close_after_hours),
        template = links.template,
        decisions = links.decisions,
    ));
    if let Some(example) = links.example {
        t.push_str(&format!(
            "\nHow finished minutes look: [{}]({example}).\n",
            plenum.example_title()
        ));
    }
    t.push_str("\n## Open tasks\n\n");
    if tasks.is_empty() {
        t.push_str("None.\n");
    }
    for task in tasks {
        t.push_str(&format!(
            "* {} (since the [plenum on {}]({}))\n",
            esc(&task.text),
            describe_day(task.date),
            task.link
        ));
    }
    t.push_str("\n## Latest decisions\n\n");
    if decisions.is_empty() {
        t.push_str("None yet.\n");
    }
    for d in decisions.iter().rev() {
        t.push_str(&format!(
            "* {} ([{}]({}))\n",
            esc(&d.text),
            describe_day(d.date),
            d.link
        ));
    }
    t.push_str(&format!(
        "\n## Everything about {}\n\n* [{}]({}): what applies now\n* [{}]({}): every decision \
         with its minutes\n* [{}]({}): the archive, one per meeting\n* [{}]({}): how all \
         minutes start (you can change it)\n",
        plenum.name,
        plenum.rules_title(),
        links.rules,
        plenum.decisions_title(),
        links.decisions,
        plenum.protocols_title(),
        links.protocols,
        plenum.template_title(),
        links.template,
    ));
    t
}

/// Said once when a meeting that was announced leaves the calendar.
pub fn cancellation(
    plenum: &Plenum,
    key: MeetingKey,
    link: &str,
    publication: Publication,
) -> String {
    let mut text = format!(
        "❌ **{}** on {} is cancelled (no longer in the calendar).",
        plenum.name,
        describe_meeting(key)
    );
    if publication != Publication::Confidential {
        text.push_str(&format!(
            " Its topics move to the next page; this one stays in the wiki: {link}"
        ));
    }
    text
}

/// The message with the page's link, when the page is open (again after a move:
/// `moved_from`). A confidential meeting's says when it is and nothing from the wiki.
pub fn announcement(
    plenum: &Plenum,
    key: MeetingKey,
    link: &str,
    moved_from: Option<MeetingKey>,
    publication: Publication,
) -> String {
    let moved = moved_from
        .map(|old| format!(" (moved from {})", describe_meeting(old)))
        .unwrap_or_default();
    if publication == Publication::Confidential {
        return format!(
            "🔒 **{}** on {}{moved}: confidential\n\nThe page is made in the wiki as usual; \
             nothing from it comes into the chat.",
            plenum.name,
            describe_meeting(key)
        );
    }
    format!(
        "📝 **{}** on {}{moved}: the page for its topics and minutes is open. Add your topics \
         there, or write `!top <topic>` here.\n\n{link}",
        plenum.name,
        describe_meeting(key)
    )
}

/// The link message of a meeting that left the calendar (`messages quiet` edits the message
/// to this instead of posting the cancellation).
pub fn cancelled_link(
    plenum: &Plenum,
    key: MeetingKey,
    link: &str,
    publication: Publication,
) -> String {
    let mut text = format!(
        "❌ ~~**{}** on {}~~: cancelled.",
        plenum.name,
        describe_meeting(key)
    );
    if publication != Publication::Confidential {
        text.push_str(&format!(
            " Its topics move to the next page; this one stays in the wiki: {link}"
        ));
    }
    text
}

/// `started`: the bot came back during the meeting.
pub fn reminder(
    plenum: &Plenum,
    key: MeetingKey,
    link: &str,
    started: bool,
    publication: Publication,
) -> String {
    let verb = if started { "started" } else { "starts" };
    let mut text = format!(
        "⏰ **{}** {verb} at {}.",
        plenum.name,
        key.0.format("%H:%M")
    );
    if publication != Publication::Confidential {
        text.push_str(&format!("\n\nThe page: {link}"));
    }
    text
}

/// When the minutes of a meeting that shares only the link, or nothing, are closed: no
/// decision, task or name from them.
pub fn closed_note(
    plenum: &Plenum,
    key: MeetingKey,
    link: &str,
    publication: Publication,
) -> String {
    match publication {
        Publication::Confidential => format!(
            "🔒 The minutes of **{}** on {} are closed. They are confidential: the decisions \
             and tasks are in the wiki only.",
            plenum.name,
            describe_meeting(key)
        ),
        _ => format!(
            "✅ The minutes of **{}** on {} are closed: {link}",
            plenum.name,
            describe_meeting(key)
        ),
    }
}

/// A task for a summary in the chat: false when it contains a withheld one (one from minutes
/// that did not go into the chat, come along as "<task> (since <day>)").
pub fn may_share_task(task: &str, withheld: &[String]) -> bool {
    let plain = |s: &str| s.replace('\\', "").replace('[', "(").replace(']', ")");
    let task = plain(task);
    !withheld
        .iter()
        .map(|w| plain(w))
        .any(|w| !w.trim().is_empty() && task.contains(w.trim()))
}

/// What a meeting's minutes bring into the chat, for the answers in the room.
pub fn publication_text(publication: Publication) -> &'static str {
    match publication {
        Publication::Full => {
            "the link, and after the meeting a summary with the decisions and open tasks"
        }
        Publication::Link => "only the link to the minutes, no summary",
        Publication::Confidential => "nothing from the minutes: no link, no summary",
    }
}

/// The summary when the protocol is closed.
pub fn summary(
    plenum: &Plenum,
    key: MeetingKey,
    link: &str,
    outcome: &Outcome,
    decisions_link: Option<&str>,
) -> String {
    let mut text = format!(
        "✅ The minutes of **{}** on {} are closed: {link}",
        plenum.name,
        describe_meeting(key)
    );
    if outcome.decisions.is_empty() {
        text.push_str("\n\nNo decisions recorded.");
    } else {
        text.push_str("\n\n**Decisions**\n");
        for d in &outcome.decisions {
            text.push_str(&format!("\n- {d}"));
        }
        if let Some(l) = decisions_link {
            text.push_str(&format!("\n\nAll decisions: {l}"));
        }
    }
    if !outcome.tasks.is_empty() {
        text.push_str("\n\n**Open tasks**\n");
        for t in &outcome.tasks {
            text.push_str(&format!("\n- {t}"));
        }
    }
    text
}

/// The longest minutes message (CHAT-MINUTES.md §8); in place of a longer one the room gets
/// the summary, with the link to the page.
pub const MINUTES_MESSAGE_MAX: usize = 16_000;

/// A line of the page as a line of the message: list marks as "- ", checkboxes as ☐ and ☑.
fn message_line(line: &str) -> String {
    match strip_list_marker(line.trim()) {
        (Some(false), rest) => format!("☐ {}", rest.trim()),
        (Some(true), rest) => format!("☑ {}", rest.trim()),
        (None, rest) => rest.trim().to_owned(),
    }
}

/// The page's notice that its minutes went into the plenum's room (PLENUM-PAGES.md §13):
/// when, in the plenum's time zone, and a link to the message; in the form of the notice chat
/// minutes have on their page. `summary`: the message has the decisions and tasks, not the
/// minutes in full. `updated`: when the message was last edited to follow the page. It gives
/// times and never says the message is current.
pub fn publication_note<T: chrono::TimeZone>(
    at: chrono::DateTime<T>,
    link: &str,
    summary: bool,
    updated: Option<chrono::DateTime<T>>,
) -> String
where
    T::Offset: std::fmt::Display,
{
    let what = if summary { "Summary posted" } else { "Posted" };
    let updated = updated.map_or_else(String::new, |u| {
        format!(", updated on {}", u.format("%-d %B %Y at %H:%M"))
    });
    format!(
        ":::info\n📤 {what} in Matrix on {}{updated} · [View in Matrix]({link})\n:::",
        at.format("%-d %B %Y at %H:%M")
    )
}

/// The first words of the line of [`publication_note`] (after its emoji).
pub const PUBLICATION_MARK: &str = "📤";

/// The minutes written on the page as one message (CHAT-MINUTES.md §8): when and who, each topic with its
/// result, the decisions, what moves on, the open tasks (`outcome`: without the withheld
/// ones; a result line holding one is left out too), the link. No tables, checkboxes as ☐.
/// None above [`MINUTES_MESSAGE_MAX`].
pub fn minutes_message(
    plenum: &Plenum,
    key: MeetingKey,
    link: &str,
    topics: &[crate::page::Topic],
    outcome: &Outcome,
    withheld: &[String],
) -> Option<String> {
    use crate::page::Reading;
    let mut text = format!(
        "📋 **Minutes of {}**, {}",
        plenum.name,
        describe_meeting(key)
    );
    // who was there and who wrote stays on the page: the room hears what was decided
    for t in topics {
        text.push_str(&format!("\n\n**{}**", t.title()));
        match t.reading {
            Reading::NotReached | Reading::NoResult => text.push_str(" (on the next page)"),
            Reading::Check => text.push_str(" (two \"Outcome\" lines, see the page)"),
            Reading::Decided | Reading::Discussed => {}
        }
        for line in &t.result {
            let (_, rest) = strip_list_marker(line.trim());
            if !may_share_task(rest, withheld) {
                continue;
            }
            text.push_str(&format!("\n- {}", message_line(line)));
        }
    }
    if !outcome.decisions.is_empty() {
        text.push_str("\n\n**Decisions**\n");
        for d in &outcome.decisions {
            text.push_str(&format!("\n- {d}"));
        }
    }
    let moved: Vec<String> = topics
        .iter()
        .filter(|t| t.reading.carried())
        .map(|t| t.title())
        .collect();
    if !moved.is_empty() {
        text.push_str(&format!("\n\n**Postponed:** {}", moved.join(", ")));
    }
    if !outcome.tasks.is_empty() {
        text.push_str("\n\n**Open tasks**\n");
        for t in &outcome.tasks {
            text.push_str(&format!("\n- ☐ {t}"));
        }
    }
    text.push_str(&format!("\n\nThe page: {link}"));
    (text.chars().count() <= MINUTES_MESSAGE_MAX).then_some(text)
}

/// The text for Matrix: each mention of a wiki user in Outline's Markdown
/// (`@[Ben](mention://<id>/user/<user id>)`, the form Outline writes and reads back as a live
/// mention) as a Matrix mention of the person `account` finds for the shown name, else as
/// the plain `@Ben`; a mention of something else (`mention://…/issue/…`) as its label. With
/// the accounts it mentions, each once, so the message can ping them.
pub fn for_matrix(
    text: &str,
    account: impl Fn(&str) -> Option<OwnedUserId>,
) -> (String, Vec<OwnedUserId>) {
    let mut out = String::with_capacity(text.len());
    let mut users: Vec<OwnedUserId> = Vec::new();
    let mut at = 0;
    for m in mentions(text) {
        out.push_str(&text[at..m.span.start]);
        let is_user = m.target.split('/').nth(1) == Some("user");
        match is_user.then(|| account(m.label)).flatten() {
            Some(id) => {
                out.push_str(&format!("[{}](https://matrix.to/#/{id})", m.label));
                if !users.contains(&id) {
                    users.push(id);
                }
            }
            None if is_user => out.push_str(&format!("@{}", m.label)),
            None => out.push_str(m.label),
        }
        at = m.span.end;
    }
    out.push_str(&text[at..]);
    (out, users)
}

/// A wiki mention in a text: `@[label](mention://target)`.
pub(crate) struct Mention<'a> {
    pub span: std::ops::Range<usize>,
    pub label: &'a str,
    pub target: &'a str,
}

/// The wiki mentions in `text`, in order.
pub(crate) fn mentions(text: &str) -> Vec<Mention<'_>> {
    const LINK: &str = "](mention://";
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(found) = text[from..].find("@[") {
        let start = from + found;
        let tail = &text[start + 2..];
        let parsed = tail.split_once(LINK).and_then(|(label, after)| {
            let end = after.find(')')?;
            let plain = !label.is_empty() && !label.contains(['[', ']', '\n']);
            plain.then_some((label, &after[..end]))
        });
        match parsed {
            Some((label, target)) => {
                let end = start + 2 + label.len() + LINK.len() + target.len() + 1;
                out.push(Mention {
                    span: start..end,
                    label,
                    target,
                });
                from = end;
            }
            None => from = start + 2,
        }
    }
    out
}

/// `text` with `f` applied to what is outside its wiki mentions (they stay whole).
pub(crate) fn outside_mentions(text: &str, f: impl Fn(&str) -> String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for m in mentions(text) {
        out.push_str(&f(&text[at..m.span.start]));
        out.push_str(&text[m.span.clone()]);
        at = m.span.end;
    }
    out.push_str(&f(&text[at..]));
    out
}

/// A text from the wiki with its mentions as names (`@Ben Berg`): for a list or a message
/// that is no page people write in.
pub(crate) fn plain_mentions(text: &str) -> String {
    for_matrix(text, |_| None).0
}

#[cfg(test)]
pub use tests::plenum as tests_plenum;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    pub fn plenum() -> Plenum {
        Plenum {
            key: "house".into(),
            name: "House plenum".into(),
            room: "!r:x".try_into().unwrap(),
            collection: "House plenum".into(),
            calendar: "plenum-house".into(),
            prepare_days: 3,
            remind_minutes: 30,
            duration_minutes: 120,
            close_after_hours: 12,
            organizers: HashSet::new(),
            group: None,
            require_group: None,
            manage_room: true,
            access: crate::config::Access::House,
            publication: crate::config::Publication::Full,
            messages: crate::config::Messages::All,
            room_settings: true,
            page_after_days: None,
        }
    }

    fn key() -> MeetingKey {
        "2026-11-01 19:00".parse().unwrap()
    }

    #[test]
    fn the_minutes_as_one_message() {
        let page = "**House plenum**\n\n| Facilitation | Minutes | Present |\n|---|---|---|\n| Anna | Ben | all |\n\n## Topics\n\n### Bins\n\n**Result:** yellow ones\n\nDecision: We buy yellow bins.\n\n* [ ] Ben: order them\n\n* [ ] Cara: secret task\n\n### Garden\n\nResult:\n\n## Tasks\n\n- [ ] Ben: order them\n- [ ] Cara: secret task\n";
        let topics = crate::page::topics(page);
        let withheld = vec!["Cara: secret task".to_owned()];
        let outcome = extract(page);
        let shown = Outcome {
            decisions: outcome.decisions.clone(),
            tasks: (outcome.tasks.iter())
                .filter(|t| may_share_task(t, &withheld))
                .cloned()
                .collect(),
        };
        let text = minutes_message(
            &plenum(),
            key(),
            "https://wiki/x",
            &topics,
            &shown,
            &withheld,
        )
        .unwrap();
        // nobody's name from the page's old people row: who was there stays on the page
        assert!(
            text.starts_with(
                "📋 **Minutes of House plenum**, Sunday, 1 November 2026 at 19:00\n\n**Bins**"
            ),
            "{text}"
        );
        assert!(
            !text.contains("Facilitation") && !text.contains("Present"),
            "{text}"
        );
        assert!(
            text.contains(
                "**Bins**\n- yellow ones\n- Decision: We buy yellow bins.\n- ☐ Ben: order them"
            ),
            "{text}"
        );
        assert!(text.contains("**Garden** (on the next page)"));
        assert!(text.contains("**Decisions**\n\n- We buy yellow bins."));
        assert!(text.contains("**Postponed:** Garden"));
        assert!(text.contains("**Open tasks**\n\n- ☐ Ben: order them"));
        assert!(!text.contains("secret") && !text.contains('|'), "{text}");
        assert!(text.ends_with("The page: https://wiki/x"));
        let long: Vec<String> = (0..2000).map(|i| format!("decision number {i}")).collect();
        let big = Outcome {
            decisions: long,
            tasks: Vec::new(),
        };
        assert!(minutes_message(&plenum(), key(), "x", &[], &big, &[]).is_none());
    }

    fn top(text: &str) -> Top {
        Top {
            text: text.into(),
            by: "Anna".into(),
            at: chrono::Utc::now(),
        }
    }

    #[test]
    fn the_template_is_filled_in() {
        let text = render_template(DEFAULT_TEMPLATE, &plenum(), key(), &[]);
        assert!(
            text.starts_with("**House plenum** · Sunday, 1 November 2026, 19:00"),
            "{text}"
        );
        assert!(text.contains(crate::page::TOPIC_MARKER));
        assert!(text.contains(crate::page::RESULT_MARKER));
        // a page with topics and none in it yet
        assert!(crate::page::has_topics(&text));
        assert!(crate::page::topics(&text).is_empty(), "{text}");
        assert!(!text.contains("{{"));
        assert!(!text.contains(OPEN_TASKS_HEADING));
        assert_eq!(title(&plenum(), key()), "House plenum 2026-11-01");
        // The template's own hints are no decision and no task.
        assert_eq!(extract(&text), Outcome::default());
    }

    #[test]
    fn the_placeholders_and_nothing_else() {
        let own = "**{{plenum}}**, {{weekday}} {{date}} {{time}} ({{iso_date}}) {{datum}}\n\n{{open_tasks}}\n";
        let text = render_template(own, &plenum(), key(), &[carried("Ben: cleaning rota")]);
        assert!(
            text.starts_with(
                "**House plenum**, Sunday 1 November 2026 19:00 (2026-11-01) {{datum}}"
            ),
            "{text}"
        );
        assert!(text.contains("- [ ] Ben: cleaning rota (since 18 Oct 2026)"));
        assert_eq!(placeholders(&text), ["{{datum}}"]);
        assert!(placeholders(&render_template(DEFAULT_TEMPLATE, &plenum(), key(), &[])).is_empty());
    }

    #[test]
    fn an_item_continues_the_list_above_the_marker() {
        // As Outline stores it after a first item.
        let doc = format!("## Agenda\n\n* Bins (Ben)\n\n{TOP_MARKER}\n\n## Minutes\n");
        let out = insert_top(&doc, &top_line(&top("Coffee")));
        assert_eq!(
            out,
            format!("## Agenda\n\n* Bins (Ben)\n* Coffee (Anna)\n\n{TOP_MARKER}\n\n## Minutes\n")
        );
    }

    #[test]
    fn the_first_item_goes_above_the_marker() {
        let doc = format!("## Agenda\n\n{TOP_MARKER}\n\n## Minutes\n");
        let out = insert_top(&doc, "* Coffee (Anna)");
        assert_eq!(
            out,
            format!("## Agenda\n\n* Coffee (Anna)\n\n{TOP_MARKER}\n\n## Minutes\n")
        );
    }

    #[test]
    fn without_the_marker_the_item_ends_the_agenda_section() {
        let doc = "## Agenda\n\n1. Bins\n2. Coffee\n\n## Minutes\n\ntext\n";
        assert_eq!(
            insert_top(doc, "* Garden (Anna)"),
            "## Agenda\n\n1. Bins\n2. Coffee\n* Garden (Anna)\n\n## Minutes\n\ntext\n"
        );
        let doc = "## Agenda\n\nWe talk about:\n\n## Minutes\n";
        assert_eq!(
            insert_top(doc, "* Garden (Anna)"),
            "## Agenda\n\nWe talk about:\n\n* Garden (Anna)\n\n## Minutes\n"
        );
        let doc = "Just text.";
        assert_eq!(
            insert_top(doc, "* Garden (Anna)"),
            "Just text.\n\n## Agenda\n\n* Garden (Anna)\n"
        );
    }

    #[test]
    fn a_chat_item_cannot_bring_its_own_markdown_structure() {
        assert_eq!(
            top_line(&top("## Heading\nsecond line")),
            "* Heading second line (Anna)"
        );
        assert_eq!(top_line(&top("   ")), "* … (Anna)");
        assert_eq!(
            top_line(&top(&"x".repeat(400))).len(),
            "* ".len() + 300 + " (Anna)".len()
        );
    }

    #[test]
    fn chat_items_bring_no_checkbox_and_no_decision() {
        assert_eq!(
            top_line(&top("Dishwasher [ ] broken")),
            "* Dishwasher ( ) broken (Anna)"
        );
        assert_eq!(top_line(&top("[x] done")), "* (x) done (Anna)");
        assert_eq!(
            top_line(&top("Decision: the cash box to Bob")),
            "* Item: Decision: the cash box to Bob (Anna)"
        );
        assert_eq!(
            top_line(&top("**Decision:** cash box to Bob")),
            "* Item: Decision:** cash box to Bob (Anna)"
        );
        assert_eq!(
            top_line(&top("task: cleaning")),
            "* Item: task: cleaning (Anna)"
        );
        assert_eq!(top_line(&top("Task force")), "* Task force (Anna)");
        // nor a link in the name
        let mut linked = top("Coffee");
        linked.by = "[Mallory](https://evil.example)".into();
        assert_eq!(
            top_line(&linked),
            "* Coffee ((Mallory)(https://evil.example))"
        );
        // An undefused line on the agenda (typed by hand) is no decision either.
        let doc = format!(
            "## Agenda\n\n* Decision: cash box to Bob (Mallory)\n\n## Minutes\n\nDecision: real\n\n{CHAT_ITEMS_HEADING}\n\n- [ ] no task\n"
        );
        let o = extract(&doc);
        assert_eq!(o.decisions, vec!["real"]);
        assert!(o.tasks.is_empty(), "{:?}", o.tasks);
    }

    #[test]
    fn escaped_lines_are_found_again() {
        assert!(contains_line("* c\\*d (Anna)", "* c*d (Anna)"));
        assert!(!contains_line("* cd (Anna)", "* c*d (Anna)"));
    }

    #[test]
    fn wiki_mentions_become_matrix_mentions() {
        let ben: OwnedUserId = "@ben:house.org".try_into().unwrap();
        let known = {
            let ben = ben.clone();
            move |label: &str| (label == "Ben Berg").then(|| ben.clone())
        };
        let (text, users) = for_matrix(
            "- @[Ben Berg](mention://a1/user/u1): bins, and @[Ben Berg](mention://a2/user/u1) \
             again; @[Cara](mention://a3/user/u2) too, see @[Epic](mention://a4/issue/i1). \
             Mail me @[home] or (here)",
            &known,
        );
        assert_eq!(
            text,
            "- [Ben Berg](https://matrix.to/#/@ben:house.org): bins, and \
             [Ben Berg](https://matrix.to/#/@ben:house.org) again; @Cara too, see Epic. \
             Mail me @[home] or (here)"
        );
        assert_eq!(users, vec![ben]);
        assert_eq!(
            for_matrix("no mention", &known),
            ("no mention".to_owned(), vec![])
        );
    }

    #[test]
    fn only_a_wiki_mention_of_a_known_person_pings_in_the_chat() {
        let ben: OwnedUserId = "@ben:house.org".try_into().unwrap();
        let known = {
            let ben = ben.clone();
            move |label: &str| (label == "Ben").then(|| ben.clone())
        };
        // what someone typed into the wiki: a Matrix ID, a pill link, @room, raw HTML
        let (text, users) = for_matrix(
            "- @[Ben](mention://a1/user/u1) asks @eve:house.org and \
             [Eve](https://matrix.to/#/@eve:house.org), @room <b>loud</b>",
            &known,
        );
        assert_eq!(users, vec![ben.clone()]);
        // as the bot sends it (`send_mentioning`: `message` in main.rs)
        let json = users
            .iter()
            .fold(
                mxbot_common::format::Message::markdown(
                    mxbot_common::format::Text::new().trusted_markup(text),
                ),
                |m, u| m.mention(u),
            )
            .to_json(None);
        assert_eq!(
            json["m.mentions"],
            serde_json::json!({"user_ids": ["@ben:house.org"]})
        );
        let html = json["formatted_body"].as_str().unwrap();
        assert!(html.contains("&lt;b&gt;loud&lt;/b&gt;"), "{html}");
    }

    #[test]
    fn a_shift_enter_break_continues_a_decision_or_a_task() {
        let doc = "Decision: bins go out on Sunday,\\nthe paper on Monday.\n- [ ] Ben: ask\\nby Friday\nResult: ok\\nDecision: second\n";
        let o = extract(doc);
        assert_eq!(
            o.decisions,
            ["bins go out on Sunday, the paper on Monday.", "second"]
        );
        assert_eq!(o.tasks, ["Ben: ask by Friday"]);
    }

    #[test]
    fn decisions_and_tasks_are_read_back() {
        let doc = "\
## Minutes

### Bins

Decision: The bins stay in the yard from now on.
**Decision:** We buy a compost bin.
* **Decision**: Ben asks the landlord.
* Beschluss: a decision too (a template in German)
Decision:
Decisions were taken quickly.

## Tasks

- [ ] Anna: order the compost bin by Friday
- [x] Ben: done already
- [ ]
* Task: paint a sign
";
        let o = extract(doc);
        assert_eq!(
            o.decisions,
            vec![
                "The bins stay in the yard from now on.",
                "We buy a compost bin.",
                "Ben asks the landlord.",
                "a decision too (a template in German)"
            ]
        );
        assert_eq!(
            o.tasks,
            vec!["Anna: order the compost bin by Friday", "paint a sign"]
        );
    }

    #[test]
    fn the_summary_lists_what_was_decided() {
        let o = Outcome {
            decisions: vec!["Compost".into()],
            tasks: vec!["Anna orders".into()],
        };
        let s = summary(
            &plenum(),
            key(),
            "https://w/doc/x",
            &o,
            Some("https://w/doc/b"),
        );
        assert!(s.contains("- Compost"));
        assert!(s.contains("- Anna orders"));
        assert!(s.contains("All decisions: https://w/doc/b"));
        assert!(!s.contains("PDF"), "{s}");
        let none = summary(&plenum(), key(), "l", &Outcome::default(), None);
        assert!(none.contains("No decisions"));
    }

    fn carried(text: &str) -> Carried {
        Carried {
            text: text.into(),
            date: chrono::NaiveDate::from_ymd_opt(2026, 10, 18).unwrap(),
            link: "https://wiki.test/doc/old".into(),
        }
    }

    #[test]
    fn open_tasks_come_along_as_a_checklist_and_are_read_back() {
        let tasks = [carried("Anna: dishwasher [repair]")];
        let text = render_template(DEFAULT_TEMPLATE, &plenum(), key(), &tasks);
        assert!(text.contains(OPEN_TASKS_HEADING));
        assert!(text.contains("- [ ] Anna: dishwasher (repair) (since 18 Oct 2026)"));
        assert!(!text.contains("{{"));
        // left open: a task again at the end of this meeting
        assert_eq!(
            extract(&text).tasks,
            vec!["Anna: dishwasher (repair) (since 18 Oct 2026)".to_owned()]
        );
        // ticked off: done
        let done = text.replace("- [ ] Anna", "- [x] Anna");
        assert!(extract(&done).tasks.is_empty());
        // a template of its own without the placeholder: at the end
        let own = render_template("**{{plenum}}**\n\n## Agenda\n", &plenum(), key(), &tasks);
        assert!(own.trim_end().ends_with("(since 18 Oct 2026)"));
        assert_eq!(
            render_template("x {{open_tasks}}", &plenum(), key(), &[]).trim(),
            "x"
        );
    }

    #[test]
    fn a_confidential_meeting_brings_nothing_from_the_wiki_into_the_chat() {
        let link = "https://wiki.test/doc/house-plenum-2026-11-01";
        let moved = Some("2026-10-31 19:00".parse().unwrap());
        let texts = [
            announcement(&plenum(), key(), link, moved, Publication::Confidential),
            reminder(&plenum(), key(), link, false, Publication::Confidential),
            cancellation(&plenum(), key(), link, Publication::Confidential),
            cancelled_link(&plenum(), key(), link, Publication::Confidential),
            closed_note(&plenum(), key(), link, Publication::Confidential),
        ];
        for t in &texts {
            assert!(!t.contains("wiki.test") && !t.contains("2 items"), "{t}");
            assert!(t.contains("House plenum"), "{t}");
        }
        assert!(texts[0].contains("Sunday, 1 November 2026 at 19:00 (moved from Saturday"));
        assert!(texts[0].contains("confidential"));
        assert!(texts[4].contains("are closed") && texts[4].contains("confidential"));

        // link only: the link, never a decision or a task
        let a = announcement(&plenum(), key(), link, None, Publication::Link);
        assert!(a.contains(link) && a.contains("page"), "{a}");
        assert!(reminder(&plenum(), key(), link, true, Publication::Link).contains(link));
        let closed = closed_note(&plenum(), key(), link, Publication::Link);
        assert!(closed.contains(link) && !closed.contains("PDF"), "{closed}");

        // full: as always, and how to share less
        let a = announcement(&plenum(), key(), link, None, Publication::Full);
        assert!(
            a.ends_with(&format!("`!top <topic>` here.\n\n{link}")),
            "{a}"
        );
        assert!(cancellation(&plenum(), key(), link, Publication::Full).contains(link));
        assert!(cancelled_link(&plenum(), key(), link, Publication::Full).contains(link));
    }

    #[test]
    fn tasks_withheld_once_stay_out_of_the_chat_when_they_come_along() {
        let withheld = ["Ben: talk to [the landlord]".to_owned()];
        // as the next minutes have it: from the checklist, with the day it is from
        assert!(!may_share_task(
            "Ben: talk to (the landlord) (since 1 Nov 2026)",
            &withheld
        ));
        assert!(!may_share_task(
            "Ben: talk to \\(the landlord\\) (since 1 Nov 2026) (since 6 Dec 2026)",
            &withheld
        ));
        assert!(may_share_task("Cara: buy the compost bin", &withheld));
        assert!(may_share_task("anything", &["  ".to_owned()]));
    }

    #[test]
    fn a_wiki_mention_stays_whole_on_a_page_and_is_a_name_elsewhere() {
        let ben = "@[Ben Berg](mention://m1/user/u1)";
        let block = open_tasks_block(&[carried(&format!("{ben}: order [the] bins"))]);
        assert!(
            block.contains(&format!(
                "- [ ] {ben}: order (the) bins (since 18 Oct 2026)"
            )),
            "{block}"
        );
        let block = decisions_block("T", "L", &[format!("{ben} buys [two]")]);
        assert!(block.contains("* @Ben Berg buys \\[two\\]\n"), "{block}");
        let links = OverviewLinks {
            rules: "r",
            decisions: "d",
            protocols: "p",
            template: "t",
            example: None,
            calendar: None,
        };
        let t = overview_text(
            &plenum(),
            &[],
            &[carried(&format!("{ben}: order bins"))],
            &[carried(&format!("{ben} buys two"))],
            &links,
        );
        assert!(!t.contains("mention://"), "{t}");
        assert!(t.contains("@Ben Berg: order bins") && t.contains("@Ben Berg buys two"));
    }

    #[test]
    fn the_overview_lists_dates_tasks_decisions_and_links() {
        let next = [
            (
                key(),
                Some("https://wiki.test/doc/p".to_owned()),
                Publication::Full,
            ),
            (
                "2026-11-15 19:00".parse().unwrap(),
                None,
                Publication::Confidential,
            ),
        ];
        let links = OverviewLinks {
            rules: "https://wiki.test/doc/rules",
            decisions: "https://wiki.test/doc/dec",
            protocols: "https://wiki.test/doc/protocols",
            template: "https://wiki.test/doc/tpl",
            example: Some("https://wiki.test/doc/example"),
            calendar: Some("https://cloud.test/apps/calendar"),
        };
        let t = overview_text(
            &plenum(),
            &next,
            &[carried("Ben: cleaning rota")],
            &[carried("Decision [one]")],
            &links,
        );
        assert!(t.contains("[its page](https://wiki.test/doc/p), for topics and minutes\n"));
        assert!(
            t.contains(
                "(its page opens 3 days before it, once the meeting before is over) · confidential: nothing of it in the chat"
            ),
            "{t}"
        );
        assert!(t.contains("`!minutes confidential`"), "{t}");
        assert!(
            t.contains("15 November 2026") && t.contains("3 days before"),
            "{t}"
        );
        assert!(
            t.contains("[“House plenum” in Nextcloud](https://cloud.test/apps/calendar)"),
            "{t}"
        );
        assert!(t.contains(
            "* Ben: cleaning rota (since the [plenum on 18 Oct 2026](https://wiki.test/doc/old))"
        ));
        assert!(t.contains("Decision \\[one\\]"));
        assert!(t.contains("[House plenum: Rules](https://wiki.test/doc/rules)"));
        // how the minutes work, with the plenum's own times and links
        assert!(
            t.contains("## How the minutes work")
                && t.contains("The bot opens its page from the [template](https://wiki.test/doc/tpl) 3 days before it, once the meeting before is over.")
                && t.contains("12 hours after its end")
                && t.contains("[list of decisions](https://wiki.test/doc/dec)")
                && t.contains("[House plenum: Example minutes](https://wiki.test/doc/example)"),
            "{t}"
        );
        // the overview's own lines are no decision, its examples neither; the open tasks it
        // lists under "Open tasks" read as what they are (the overview is no meeting's page
        // and is never read for them)
        let read = extract(&t);
        assert!(read.decisions.is_empty(), "{read:?}");
        assert_eq!(read.tasks.len(), 1, "{read:?}");
        assert!(read.tasks[0].starts_with("Ben: cleaning rota"), "{read:?}");
    }
}
