//! A meeting's page read as topics (docs/PLENUM-PAGES.md §4.3): what was decided, discussed or
//! not reached, the topics carried onto the next page, the result box at the top and the
//! topic a `!top` adds. Pure text functions on the Markdown Outline gives back.
//!
//! Outline gives back its own spelling (checked against 1.12.0, `a_page_in_a_real_outline`):
//! emphasis as `*`/`**` (underline `__`), list items as `* `, most escapes dropped (`_`, `[`
//! without `](`, `#` inside a line), a Shift-Enter break as `\n` inside the line.

use crate::{
    protocol::{after_label, clean, plain_mentions, strip_list_marker, DECISION_LABELS},
    schedule::describe_day,
    state::Top,
};
use chrono::NaiveDate;

/// Where the result box goes (the top of the default template). Plain text: Outline keeps it.
pub const RESULT_MARKER: &str =
    "➕ The bot writes the result here after the plenum (please leave this line).";

/// Where topics from the chat and carried topics go (the end of "Topics").
pub const TOPIC_MARKER: &str =
    "➕ Topics from the chat are added above this line (please leave it).";

/// The bold title the result box starts with; a page that has it has its box.
pub const BOX_TITLE: &str = "Result of the plenum";

/// The heading topics go under on a page that has none (an edited template).
pub const TOPICS_HEADING: &str = "## Topics";

const TOPICS: [&str; 2] = ["topics", "themen"];
/// Headings that end the topics (exactly these titles, any level).
const ENDS: [&str; 4] = [
    "tasks",
    "aufgaben",
    "open tasks",
    "open tasks from the last plenum",
];
const RESULT_LABELS: [&str; 2] = ["result", "ergebnis"];
/// The two labels the bot writes below a topic's heading: what it is about, what came of it.
pub const BACKGROUND: &str = "**Background**";
pub const OUTCOME: &str = "**Outcome**";
const CARRIED_LINE: &str = "Carried over from the";

/// The page's lines: a Shift-Enter break (Outline writes it as `\n` inside the line) splits a
/// line, and a line that is only `\` (an empty paragraph) is empty. An escaped backslash
/// (`\\`) stays.
pub fn lines(markdown: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in markdown.lines() {
        let mut line = String::new();
        let mut chars = raw.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.peek() {
                    Some('\\') => {
                        line.push_str("\\\\");
                        chars.next();
                    }
                    Some('n') => {
                        chars.next();
                        out.push(std::mem::take(&mut line));
                    }
                    _ => line.push(c),
                }
            } else {
                line.push(c);
            }
        }
        if line.trim() == "\\" {
            line.clear();
        }
        out.push(line);
    }
    out
}

/// `(level, title)` of a heading line, the title lower case without emphasis.
fn heading(line: &str) -> Option<(usize, String)> {
    let t = line.trim_start();
    let level = t.chars().take_while(|c| *c == '#').count();
    if level == 0 || level > 6 || !t[level..].starts_with(' ') {
        return None;
    }
    let title = clean(&t[level..])
        .trim_end_matches(':')
        .trim()
        .to_lowercase();
    Some((level, title))
}

/// A heading that ends the topics: "Tasks" and the like, at the level of "Topics" or above (a
/// topic of that name further down is a topic).
fn is_ending(level: usize, title: &str, topics_level: usize) -> bool {
    level <= topics_level && ENDS.contains(&title)
}

/// The kinds of notice Outline has (`:::info` …).
const NOTICES: [&str; 4] = [":::info", ":::success", ":::warning", ":::tip"];

/// Whether `lines[i]` opens a notice that is closed further down.
fn opens_notice<S: AsRef<str>>(lines: &[S], i: usize) -> bool {
    NOTICES.contains(&lines[i].as_ref().trim())
        && lines[i + 1..].iter().any(|l| l.as_ref().trim() == ":::")
}

/// The level of the page's topics: the first heading's under "Topics", else one below it.
pub fn topics_level(markdown: &str) -> usize {
    let ls: Vec<&str> = markdown.lines().collect();
    let Some(start) = topics_heading(&ls) else {
        return 3;
    };
    let own = heading(ls[start]).map_or(2, |(lv, _)| lv);
    ls[start + 1..]
        .iter()
        .map_while(|l| match heading(l) {
            Some((lv, t)) if is_ending(lv, &t, own) => None,
            h => Some(h),
        })
        .flatten()
        .map(|(lv, _)| lv)
        .next()
        .unwrap_or((own + 1).min(6))
}

/// A block of the bot (its heading `### `) at the page's topics level.
pub fn at_level(block: &str, level: usize) -> String {
    match block.strip_prefix("### ") {
        Some(rest) if level != 3 => format!("{} {rest}", "#".repeat(level.clamp(1, 6))),
        _ => block.to_owned(),
    }
}

/// The index of the "Topics" heading among `lines`.
fn topics_heading<S: AsRef<str>>(lines: &[S]) -> Option<usize> {
    lines
        .iter()
        .position(|l| heading(l.as_ref()).is_some_and(|(_, t)| TOPICS.contains(&t.as_str())))
}

/// The bot's marker lines (also the one of the template before 2026-11-07).
pub fn is_marker(line: &str) -> bool {
    let t = line.trim();
    t == RESULT_MARKER || t == TOPIC_MARKER || t == crate::protocol::TOP_MARKER
}

/// How a topic was read at close.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reading {
    /// A decision in the topic.
    Decided,
    /// Something after "Result:", no decision.
    Discussed,
    /// "Result:" with nothing after it.
    NotReached,
    /// No "Result:" line and no decision: carried, so nothing is lost.
    NoResult,
    /// Two "Result:" lines (reordered or pasted): told, not carried.
    Check,
}

impl Reading {
    pub fn carried(self) -> bool {
        matches!(self, Reading::NotReached | Reading::NoResult)
    }
}

/// One topic of a page.
#[derive(Clone, Debug, PartialEq)]
pub struct Topic {
    /// The heading's text as Outline wrote it.
    pub heading: String,
    pub reading: Reading,
    /// The lines before its result (all of them without a result line), notices and the
    /// bot's markers left out, the "Carried over" line too.
    pub preparation: Vec<String>,
    /// Its decisions, cleaned.
    pub decisions: Vec<String>,
    /// Its result: the text after "Result:" and the lines after it, empty ones left out.
    pub result: Vec<String>,
}

impl Topic {
    /// The title as text: without emphasis (Outline's `*`, `**`, `__`) or escapes; a single
    /// `_` is a literal one.
    pub fn title(&self) -> String {
        plain(&self.heading)
    }
}

/// Outline's Markdown of a line as text: escapes resolved, emphasis markers dropped.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            }
            '*' => {}
            '_' if chars.peek() == Some(&'_') => {
                chars.next();
            }
            _ => out.push(c),
        }
    }
    out.trim().to_owned()
}

/// Whether the page is written in topics (it has a "Topics" heading): `!top` adds a topic
/// there, a line to the agenda elsewhere (pages of the old template).
pub fn has_topics(markdown: &str) -> bool {
    let ls: Vec<&str> = markdown.lines().collect();
    topics_heading(&ls).is_some()
}

/// The page's topics (§4.3): the headings after "Topics" up to "Tasks" (or the end). The
/// first one's level is the topics' level: a heading at that level or above starts a topic, a
/// deeper one belongs to the topic above it.
pub fn topics(markdown: &str) -> Vec<Topic> {
    // without the help and the result box; what people wrote in other notices counts. The
    // lines as `protocol::extract` reads them (a Shift-Enter piece that continues a decision
    // is a part of it), or the box would show the decision twice, once from each reading.
    let ls = crate::protocol::joined_lines(&without_box(markdown));
    let Some(start) = topics_heading(&ls) else {
        return Vec::new();
    };
    let own = heading(&ls[start]).map_or(2, |(lv, _)| lv);
    // the area, without markers
    let mut area: Vec<&str> = Vec::new();
    for l in ls.iter().skip(start + 1) {
        if heading(l).is_some_and(|(lv, title)| is_ending(lv, &title, own)) {
            break;
        }
        if is_marker(l) {
            continue;
        }
        area.push(l);
    }
    let Some(level) = area.iter().find_map(|l| heading(l)).map(|(lv, _)| lv) else {
        return Vec::new();
    };
    let starts = |l: &str| heading(l).is_some_and(|(lv, _)| lv <= level);
    let mut out = Vec::new();
    let mut i = 0;
    while i < area.len() {
        if !starts(area[i]) {
            i += 1;
            continue;
        }
        let head = area[i]
            .trim_start()
            .trim_start_matches('#')
            .trim()
            .to_owned();
        let end = (i + 1..area.len())
            .find(|&j| starts(area[j]))
            .unwrap_or(area.len());
        out.push(read(head, &area[i + 1..end]));
        i = end;
    }
    out
}

/// The text after the label of a topic's result at the start of the line ("Outcome: we
/// talked", "Result:", "Ergebnis:"), empty for the label alone ("**Outcome**", a heading
/// "#### Outcome"): every word and way of writing it that the reader of minutes knows
/// (`record::outcome_label`).
fn result_label(line: &str) -> Option<String> {
    let (_, rest) = strip_list_marker(line.trim());
    let rest = rest.trim();
    RESULT_LABELS
        .iter()
        .find_map(|label| after_label(rest, label))
        .or_else(|| crate::record::outcome_label(rest).map(|t| clean(&t)))
}

/// The decision a line holds: one starting with "Decision:" (or another word for it:
/// "Approved:", "Beschlossen:", "[Decision]"; `record::line_item`) or with a
/// decision's marker, also right after the result's label ("Outcome: ✅ we buy one").
pub(crate) fn decision_in(line: &str) -> Option<String> {
    let (_, rest) = strip_list_marker(line.trim());
    let rest = rest.trim();
    let after_result = RESULT_LABELS
        .iter()
        .find_map(|label| after_label(rest, label));
    let text = after_result.as_deref().unwrap_or(rest);
    DECISION_LABELS
        .iter()
        .find_map(|label| after_label(text, label))
        // ("Decision: postponed", "Beschluss: vertagt auf Januar", "Decision: none, we talk
        // again" decide nothing)
        .filter(|t| crate::record::is_entry(t) && !crate::record::puts_off(t))
        .or_else(|| marked_decision(text))
        .or_else(|| {
            let (kind, text) = crate::record::line_item(rest)?;
            as_decision(kind, &clean(&text))
        })
}

/// A decision as the lists have it: a compromise and a rejection with their marks. None:
/// `kind` is no decision.
pub(crate) fn as_decision(kind: crate::record::Kind, text: &str) -> Option<String> {
    use crate::record::Kind;
    match kind {
        Kind::Approved => Some(text.to_owned()),
        Kind::Compromise => Some(format!("🤝 {text}")),
        Kind::Rejected => Some(format!("❌ {text}")),
        _ => None,
    }
}

/// The lists under a label that stands alone on a page ("**Decisions**", "Tasks:",
/// "#### ToDos"): each point of the list right below it is what the label says. Fed with a
/// page's lines in order.
#[derive(Default)]
pub(crate) struct Sections {
    /// The open label's kind, the indentation of its list's points (None: no point yet),
    /// and whether the label is a heading.
    open: Option<(crate::record::Kind, Option<usize>, bool)>,
    /// Below a label of what a topic is about ("**Background**"), up to another label that
    /// opens no list, the result's label or the next topic (outside the topics: a heading):
    /// a label there opens no list ("Decisions so far" and a list are a part of the
    /// background).
    about: bool,
    /// In a topic: a deeper heading there is a part of the topic.
    in_topic: bool,
}

impl Sections {
    /// A topic's heading: whatever its words, it ends the open label and opens none.
    pub(crate) fn topic(&mut self) {
        self.open = None;
        self.about = false;
        self.in_topic = true;
    }

    /// The heading that ends the page's topics ("## Tasks"): what follows is in no topic.
    pub(crate) fn end(&mut self) {
        self.open = None;
        self.about = false;
        self.in_topic = false;
    }

    /// A line of a topic above its result's label ([`Places::about`]): what the topic is
    /// about, where no label opens a list.
    pub(crate) fn skip(&mut self) {
        self.open = None;
        self.about = false;
    }

    /// What `line` is by the label it stands under: `(kind, text)` of a point that does not
    /// say what it is itself (no marker, no label, no checkbox). The section ends at the
    /// first line that is no point (under a heading: text may stand before the list, as the
    /// template's help does under "Tasks"), at the next label and at a heading; a point
    /// indented below another is not one of its own.
    pub(crate) fn feed(&mut self, line: &str) -> Option<(crate::record::Kind, String)> {
        use crate::record::Heads;
        let t = line.trim();
        if t.is_empty() {
            return None;
        }
        if result_label(t).is_some() {
            self.about = false;
        }
        if let Some(found) = crate::record::heads(t) {
            let is_heading = heading(t).is_some();
            let in_about = self.about && (self.in_topic || !is_heading);
            self.about = match found {
                Heads::Background => true,
                Heads::Items(_) => in_about,
                Heads::Outcome | Heads::Other => false,
            };
            self.open = match found {
                Heads::Items(kind) if !in_about => Some((kind, None, is_heading)),
                _ => None,
            };
            return None;
        }
        if heading(t).is_some() {
            self.open = None;
            self.about &= self.in_topic;
            return None;
        }
        let (checkbox, rest) = strip_list_marker(t);
        let item = rest.len() != t.len();
        let (kind, first, under_heading) = self.open.as_mut()?;
        if !item {
            if first.is_some() || !*under_heading {
                self.open = None;
            }
            return None;
        }
        let indent = line.len() - line.trim_start().len();
        match first {
            Some(n) if indent > *n => return None,
            _ => *first = Some(indent),
        }
        let own = checkbox.is_some()
            || result_label(rest).is_some()
            || crate::record::line_item(rest.trim()).is_some();
        let text = clean(rest);
        (!own && crate::record::is_entry(&text)).then_some((*kind, text))
    }
}

/// Where a page's lines (in order, as [`topics`] reads them) stand in its topics.
pub(crate) struct Places {
    /// The headings of the topics: a topic's title, never a label that makes the points
    /// below it decisions or tasks (a topic named "Aufgaben" or "Todos" is a topic, as
    /// [`topics`] reads it).
    pub(crate) heads: Vec<bool>,
    /// The lines of a topic above its result's label ("**Outcome**"), when it has one: what
    /// the topic is about (its preparation, as [`read`] has it). A list under a label there
    /// ("Decisions so far") is no decision and no task of this meeting.
    pub(crate) about: Vec<bool>,
    /// The heading that ends the topics ("## Tasks"), when there is one.
    pub(crate) end: Option<usize>,
    /// The "Topics" heading, when there is one.
    start: Option<usize>,
}

impl Places {
    /// Whether line `i` is below the "Topics" heading and above the heading that ends them.
    pub(crate) fn inside(&self, i: usize) -> bool {
        self.start.is_some_and(|s| i > s) && self.end.is_none_or(|e| i < e)
    }
}

pub(crate) fn places<S: AsRef<str>>(ls: &[S]) -> Places {
    let mut places = Places {
        heads: vec![false; ls.len()],
        about: vec![false; ls.len()],
        end: None,
        start: None,
    };
    let Some(start) = topics_heading(ls) else {
        return places;
    };
    places.start = Some(start);
    let own = heading(ls[start].as_ref()).map_or(2, |(lv, _)| lv);
    let mut level = None;
    let mut end = ls.len();
    let mut starts = Vec::new();
    for (i, l) in ls.iter().enumerate().skip(start + 1) {
        let Some((lv, title)) = heading(l.as_ref()) else {
            continue;
        };
        if is_ending(lv, &title, own) {
            end = i;
            places.end = Some(i);
            break;
        }
        if lv <= *level.get_or_insert(lv) {
            places.heads[i] = true;
            starts.push(i);
        }
    }
    for (k, &head) in starts.iter().enumerate() {
        let stop = starts.get(k + 1).copied().unwrap_or(end);
        let result = (head + 1..stop).find(|&i| result_label(ls[i].as_ref()).is_some());
        if let Some(result) = result {
            places.about[head + 1..result].fill(true);
        }
    }
    places
}

/// A decision by its marker (the template's, the chat's): "✅ …" as it is, a compromise and a
/// rejection with theirs ("🤝 …", "❌ …": decided too, and read as what they are).
fn marked_decision(text: &str) -> Option<String> {
    use crate::record::Kind;
    match crate::record::marked_line(text)? {
        (Kind::Approved, t) => Some(t),
        (Kind::Compromise, t) => Some(format!("🤝 {t}")),
        (Kind::Rejected, t) => Some(format!("❌ {t}")),
        _ => None,
    }
}

/// Whether a line postpones its topic: by its marker ("⏳ next time"), by its label
/// ("Postponed: until spring", "Vertagt: auf Januar"), as a decision that says "not now"
/// ("Beschluss: vertagt"), or as a result that says so ("Outcome: postponed", "Ergebnis:
/// vertagt auf Januar", "**Vertagt**"; `record::puts_off`).
fn postpones(line: &str) -> bool {
    use crate::record::{Heads, Kind};
    let (_, rest) = strip_list_marker(line.trim());
    let rest = rest.trim();
    let text = result_label(rest).unwrap_or_else(|| rest.to_owned());
    matches!(crate::record::line_item(&text), Some((Kind::Deferred, _)))
        || matches!(crate::record::line_item(rest), Some((Kind::Deferred, _)))
        || crate::record::heads(rest) == Some(Heads::Items(Kind::Deferred))
        || (result_label(rest).is_some() && crate::record::puts_off(&text))
}

fn read(heading: String, body: &[&str]) -> Topic {
    let body: Vec<&str> = body
        .iter()
        .copied()
        .filter(|l| !clean(l).replace(['*', '_'], "").starts_with(CARRIED_LINE))
        .collect();
    let results: Vec<usize> = (0..body.len())
        .filter(|&i| result_label(body[i]).is_some())
        .collect();
    // (a line's own decision, or a point of a list under "Decisions:" that stands below
    // the result's label when the topic has one: above it is what the topic is about)
    let mut sections = Sections::default();
    sections.topic();
    let about = results.first().copied().unwrap_or(0);
    let listed: Vec<Option<(crate::record::Kind, String)>> = (body.iter().enumerate())
        .map(|(i, l)| (i >= about).then(|| sections.feed(l)).flatten())
        .collect();
    let decisions: Vec<String> = (body.iter().zip(&listed))
        .filter_map(|(l, listed)| {
            decision_in(l).or_else(|| {
                let (kind, text) = listed.as_ref()?;
                as_decision(*kind, text)
            })
        })
        .collect();
    // "⏳ …" without a decision: not reached this time, it comes onto the next page; another
    // marked line (a task, a question, information) is its result
    let postponed = body.iter().any(|l| postpones(l));
    let marked = listed.iter().any(Option::is_some)
        || body.iter().any(|l| {
            let (_, rest) = strip_list_marker(l.trim());
            crate::record::line_item(rest.trim()).is_some()
        });
    // "**Outcome**" and below it "Vertagt." (or "später", "next time", "vertagt auf Januar")
    // first: put off, as "Outcome: vertagt" is
    let only_later = match results.as_slice() {
        [r] => {
            let said: Vec<String> = std::iter::once(result_label(body[*r]).unwrap_or_default())
                .chain(
                    body[r + 1..]
                        .iter()
                        .map(|l| clean(strip_list_marker(l.trim()).1)),
                )
                .filter(|l| !l.is_empty())
                .collect();
            said.first().is_some_and(|l| crate::record::puts_off(l))
        }
        _ => false,
    };
    let reading = match results.as_slice() {
        [_, _, ..] => Reading::Check,
        _ if !decisions.is_empty() => Reading::Decided,
        _ if postponed || only_later => Reading::NotReached,
        [] if marked => Reading::Discussed,
        [] => Reading::NoResult,
        [r] => {
            let same_line = result_label(body[*r]).unwrap_or_default();
            let after = body[r + 1..].iter().any(|l| !clean(l).is_empty());
            if same_line.is_empty() && !after {
                Reading::NotReached
            } else {
                Reading::Discussed
            }
        }
    };
    let until = results.first().copied().unwrap_or(body.len());
    let mut preparation: Vec<String> = body[..until].iter().map(|l| (*l).to_owned()).collect();
    while preparation.first().is_some_and(|l| l.trim().is_empty()) {
        preparation.remove(0);
    }
    while preparation.last().is_some_and(|l| l.trim().is_empty()) {
        preparation.pop();
    }
    let mut result: Vec<String> = Vec::new();
    if let Some(&r) = results.first() {
        let same_line = result_label(body[r]).unwrap_or_default();
        if !same_line.is_empty() {
            result.push(same_line);
        }
        result.extend(
            body[r + 1..]
                .iter()
                .filter(|l| !clean(l).is_empty())
                .map(|l| (*l).to_owned()),
        );
    }
    Topic {
        heading,
        reading,
        preparation,
        decisions,
        result,
    }
}

/// Outline's Markdown sent back: a single `_` it returns is a literal one (its emphasis is
/// `*`, its underline `__`), so it is escaped, or it would become emphasis.
fn resend(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    for (i, c) in chars.iter().enumerate() {
        let lone = *c == '_'
            && chars.get(i.wrapping_sub(1)) != Some(&'_')
            && chars.get(i + 1) != Some(&'_')
            && (i == 0 || chars[i - 1] != '\\');
        if lone {
            out.push('\\');
        }
        out.push(*c);
    }
    out
}

/// A topic carried onto the next page: its preparation with a line saying from where, open
/// checkboxes as plain points (they would be tasks twice), mentions as names, and an empty
/// result. The heading is written the way `!top` writes one, so the next page shows it as
/// it was.
pub fn carried_block(topic: &Topic, from: NaiveDate, link: &str) -> String {
    let why = match topic.reading {
        Reading::NoResult => " It had no \"Outcome\" line; if it is done, delete it here",
        _ => "",
    };
    let mut block = format!(
        "### {}\n\n*{CARRIED_LINE} [plenum on {}]({link}).{why}*\n\n",
        literal(&plain_mentions(&topic.title())),
        describe_day(from)
    );
    // who brought it in stays first; then what it is about, under its label (a topic written
    // before pages had the label gets it)
    let from = |l: &String| clean(l).to_lowercase().starts_with("from:");
    let lead = (topic.preparation.iter())
        .take_while(|l| l.trim().is_empty() || from(l))
        .count();
    let lead = if topic.preparation[..lead].iter().any(from) {
        lead
    } else {
        0
    };
    for l in topic.preparation[..lead].iter().filter(|l| from(l)) {
        block.push_str(&resend(&plain_mentions(l)));
        block.push_str("\n\n");
    }
    if !topic.preparation.iter().any(|l| is_background(l)) {
        block.push_str(BACKGROUND);
        block.push_str("\n\n");
    }
    for l in &topic.preparation[lead..] {
        let indent = &l[..l.len() - l.trim_start().len()];
        let (checkbox, rest) = strip_list_marker(l.trim());
        let line = match (checkbox, rest) {
            // nobody decided it here (a cancelled meeting's page): a proposal again
            _ if decision_in(l).is_some() => {
                format!("{indent}Proposal: {}", decision_in(l).unwrap_or_default())
            }
            // what put it off last time is no word for this time: it would put it off again
            _ if postpones(l) => match crate::record::line_item(rest.trim()) {
                Some((_, why)) => format!("{indent}Postponed last time: {}", clean(&why)),
                None => continue,
            },
            (Some(false), rest) => format!("{indent}- {rest}"),
            // a task was read at this close and goes on in the open tasks (where it is
            // ticked off): here a plain point, as a checkbox is, or it would open again
            (_, rest) => match crate::record::line_item(rest.trim()) {
                Some((crate::record::Kind::Task, task)) => format!("{indent}- {}", clean(&task)),
                _ if crate::record::heads(rest.trim())
                    == Some(crate::record::Heads::Items(crate::record::Kind::Task)) =>
                {
                    format!("{indent}Item: {}", rest.trim())
                }
                _ => l.clone(),
            },
        };
        block.push_str(&resend(&plain_mentions(&line)));
        block.push('\n');
    }
    let mut block = block.trim_end().to_owned();
    block.push_str("\n\n");
    block.push_str(OUTCOME);
    block
}

/// Whether a line is the label of what a topic is about ("**Background**", "Hintergrund:").
fn is_background(line: &str) -> bool {
    let words = clean(line).trim_end_matches(':').trim().to_lowercase();
    crate::record::heads(line) == Some(crate::record::Heads::Background)
        && ["background", "hintergrund"].contains(&words.as_str())
}

/// The heading line a block starts with.
pub fn block_heading(block: &str) -> &str {
    block.lines().next().unwrap_or_default()
}

/// A heading's title for comparing: no emphasis, escapes, case or spaces that Outline may
/// spell differently.
fn comparable(heading_line: &str) -> String {
    clean(heading_line.trim_start().trim_start_matches('#'))
        .replace(['*', '_', '\\'], "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Whether the page has a topic with the title of `heading_line` (a carried topic that is
/// there already, however Outline spells it).
pub fn has_heading(markdown: &str, heading_line: &str) -> bool {
    let wanted = comparable(heading_line);
    topics(markdown)
        .iter()
        .any(|t| comparable(&t.heading) == wanted)
}

/// Text from the chat as Markdown that stays text: no syntax of its own, escapes for what
/// Outline would read as formatting.
pub(crate) fn literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    if text.starts_with(':') {
        out.push('\\');
    }
    // ➕ as + : the bot's markers are lines of its own, never someone's text
    for c in text.replace('➕', "+").chars() {
        match c {
            '\\' | '*' | '_' | '`' | '~' | '[' | ']' | '<' | '>' | '#' | '|' => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

/// A topic from the chat (`!top`): the first line is its title, the rest what it is about.
/// A line that starts like a decision becomes a proposal, one like a result or a task an item:
/// `!top` decides nothing.
pub fn topic_block(top: &Top) -> String {
    let mut parts = top.text.lines().map(str::trim).filter(|l| !l.is_empty());
    let title: String = parts
        .next()
        .unwrap_or("…")
        .trim_start_matches(['#', '>', '*', '-', '+', '|', '_'])
        .trim()
        .chars()
        .take(200)
        .collect();
    let title = if title.is_empty() {
        "…".to_owned()
    } else {
        title
    };
    let by: String = top
        .by
        .chars()
        .filter(|c| !c.is_control())
        .take(60)
        .collect();
    // (a title that is a label would make the points below it what it says: "Decisions";
    // one that is a decision, a task or a result on its line, "Beschluss: …", is one in the
    // chat template, which writes the page's topics as headings: "## 1. Beschluss: …")
    let title = if crate::record::heads(&title).is_some()
        || crate::record::line_item(&title).is_some()
        || result_label(&title).is_some()
    {
        format!("Item: {title}")
    } else {
        title
    };
    let mut block = format!(
        "### {}\n\n**From:** {} (from the chat)\n\n{BACKGROUND}\n\n",
        literal(&title),
        literal(&by)
    );
    let mut length = 0;
    for line in parts {
        length += line.len();
        if length > 1500 {
            block.push_str("…\n\n");
            break;
        }
        let line = match decision_in(line) {
            Some(proposal) if result_label(line).is_none() => format!("Proposal: {proposal}"),
            // (a label, a marked line: `!top` decides nothing and gives nobody a task)
            _ if result_label(line).is_some()
                || decision_in(line).is_some()
                || after_label(line, "task").is_some()
                || crate::record::heads(line).is_some()
                || crate::record::line_item(strip_list_marker(line).1.trim()).is_some() =>
            {
                format!("Item: {line}")
            }
            _ => line.to_owned(),
        };
        block.push_str(&literal(&line));
        block.push_str("\n\n");
    }
    block.push_str(OUTCOME);
    block
}

/// The page, with `block` added at the topics' marker (above it), else at the end of its
/// topics, else under a "Topics" heading at its end (for a page that is being made).
pub fn insert_block(markdown: &str, block: &str) -> String {
    let ls: Vec<&str> = markdown.lines().collect();
    let block = &at_level(block, topics_level(markdown));
    let at = ls
        .iter()
        .position(|l| l.trim() == TOPIC_MARKER)
        .or_else(|| {
            let start = topics_heading(&ls)?;
            let own = heading(ls[start]).map_or(2, |(lv, _)| lv);
            Some(
                (start + 1..ls.len())
                    .find(|&j| heading(ls[j]).is_some_and(|(lv, t)| is_ending(lv, &t, own)))
                    .unwrap_or(ls.len()),
            )
        });
    match at {
        Some(i) => {
            let mut out: Vec<String> = ls[..i].iter().map(|l| (*l).to_owned()).collect();
            while out.last().is_some_and(|l| l.trim().is_empty()) {
                out.pop();
            }
            out.push(String::new());
            out.push(block.to_owned());
            out.push(String::new());
            out.extend(ls[i..].iter().map(|l| (*l).to_owned()));
            let mut text = out.join("\n");
            if markdown.ends_with('\n') {
                text.push('\n');
            }
            text
        }
        None => format!("{}\n\n{TOPICS_HEADING}\n\n{block}\n", markdown.trim_end()),
    }
}

/// The line of the heading that ends a page's topics ("Tasks" and the like), if it has one:
/// a block that goes in above it is the last topic.
pub fn end_of_topics(markdown: &str) -> Option<&str> {
    let ls: Vec<&str> = markdown.lines().collect();
    let start = topics_heading(&ls)?;
    let own = heading(ls[start]).map_or(2, |(lv, _)| lv);
    ls[start + 1..]
        .iter()
        .find(|l| heading(l).is_some_and(|(lv, t)| is_ending(lv, &t, own)))
        .copied()
}

/// How the notice that opens the chat minutes' section on a page starts (after emphasis and
/// escapes): the bot finds its section by it (CHAT-MINUTES.md §2).
pub const SECTION_MARK: &str = "📥 Posted in Matrix";

/// Whether a line is a thematic break (`---`, `***`, `___`).
pub fn is_rule(line: &str) -> bool {
    let t: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    t.len() >= 3
        && (t.chars().all(|c| c == '-')
            || t.chars().all(|c| c == '*')
            || t.chars().all(|c| c == '_'))
}

/// The line that ends the chat minutes' section on a page (CHAT-MINUTES.md §2): a line only
/// the bot writes, in the manner of the page's other marker lines. (Not a rule: people put
/// rules between topics when they edit minutes, and one inside the section would end it.)
pub const SECTION_END: &str = "⬆️ End of the minutes from Matrix (please leave this line).";

/// Whether a line is the section's end line: by its words, whatever became of the emoji
/// before them (a variation selector kept or dropped) and of Outline's escapes.
pub(crate) fn is_section_end(line: &str) -> bool {
    let words = |l: &str| -> String {
        let l = clean(l);
        l.trim_start_matches(|c: char| !c.is_ascii_alphanumeric())
            .trim()
            .to_owned()
    };
    words(line) == words(SECTION_END)
}

/// The chat minutes' section in a page's Markdown: all of it (`range`: from its notice to the
/// end of its end line) and the minutes in it (`body`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub range: std::ops::Range<usize>,
    pub body: std::ops::Range<usize>,
}

/// The section's text: its notice, the minutes, the line that ends it.
pub fn section(notice: &str, body: &str) -> String {
    format!("{notice}\n\n{body}\n\n{SECTION_END}")
}

/// A line of the bot's own on a page that is never part of chat minutes (`above`: the line
/// before it): a section whose end line would only be found behind one of them has lost its
/// own (the one found is another region's).
/// A notice's first line counts only after its `:::` line, which no message can write
/// (`minutes::to_wiki`): a message may well have a line "Result of the plenum: …".
fn ends_any_section(above: &str, line: &str) -> bool {
    let c = clean(line);
    let notice = above.trim().starts_with(":::");
    is_page_marker(line)
        || (notice
            && (c.starts_with(BOX_TITLE) || is_section_mark(line) || is_withdrawn_mark(line)))
}

/// A marker line of the page's own (the result's, the topics', the old agenda's, the PDF's):
/// never a line of chat minutes. A message that has one (minutes pasted from a page) does not
/// carry it into its section (`minutes::page_lines`): there it would end the section, and the
/// bot's patches at the marker could land in the section instead of at the page's own.
pub(crate) fn is_page_marker(line: &str) -> bool {
    let c = clean(line);
    c.starts_with(RESULT_MARKER)
        || c.starts_with(TOPIC_MARKER)
        || c.starts_with(crate::protocol::TOP_MARKER)
        || c == PDF_LINE
}

/// The first line of the chat section's notice.
fn is_section_mark(line: &str) -> bool {
    clean(line).replace('*', "").starts_with(SECTION_MARK)
}

/// The first line of the notice over withdrawn minutes that stayed on the page
/// ([`crate::minutes::WITHDRAWN_NOTICE`]).
fn is_withdrawn_mark(line: &str) -> bool {
    clean(line).contains(crate::minutes::WITHDRAWN_LINE)
}

/// The line above the link to the minutes' PDF, after a rule at the page's end. Only pages
/// closed before 2026-12-03 have it: the bot makes no PDFs any more and writes this line
/// nowhere. It is still known as a line of the bot's own ([`ends_any_section`]); the line,
/// its link and the attached file stay on those pages as they are.
pub const PDF_LINE: &str = "The minutes as a PDF:";

/// Where the chat minutes' section is in a page's Markdown: from the `:::info` line of its
/// notice (whose first line starts with [`SECTION_MARK`]) to the end of its end line
/// ([`SECTION_END`]). None: no such section, or one whose notice or end line is gone (people
/// dissolved it: its text is the page's own then). An end line found only behind a line of
/// the page's own structure (the result marker or box, the topics' marker, another region's
/// notice) is not the section's: it lost its own.
pub fn chat_section(markdown: &str) -> Option<Section> {
    notice_section(markdown, is_section_mark)
}

/// Where withdrawn chat minutes are that stayed on the page because people had changed them
/// there (under [`crate::minutes::WITHDRAWN_NOTICE`], up to the line that ended their
/// section): never read for decisions or tasks, as the thread said when they were withdrawn.
pub fn withdrawn_section(markdown: &str) -> Option<Section> {
    notice_section(markdown, is_withdrawn_mark)
}

/// A region the bot marks on a page: from an `:::info` notice whose first line `mark` knows
/// to the first end line after it ([`chat_section`]).
fn notice_section(markdown: &str, mark: fn(&str) -> bool) -> Option<Section> {
    let mut offsets = Vec::new();
    let mut at = 0;
    for line in markdown.split_inclusive('\n') {
        offsets.push((at, line));
        at += line.len();
    }
    let start =
        (1..offsets.len()).find(|&i| offsets[i - 1].1.trim() == ":::info" && mark(offsets[i].1))?;
    let mut code = false;
    let mut end = None;
    for (j, (_, line)) in offsets.iter().enumerate().skip(start + 1) {
        if code {
            code = !crate::minutes::closes_fence(line);
        } else if crate::minutes::opens_fence(line) {
            code = true;
        } else if is_section_end(line) {
            end = Some(j);
            break;
        } else if ends_any_section(offsets[j - 1].1, line) {
            return None;
        }
    }
    let end = end?;
    let close = (start + 1..end).find(|&j| offsets[j].1.trim() == ":::")?;
    let (from, _) = offsets[start - 1];
    let (to, line) = offsets[end];
    let whole = &markdown[offsets[close + 1].0..to];
    let lead = whole.len() - whole.trim_start().len();
    let body_from = offsets[close + 1].0 + lead;
    let body_to = body_from + whole.trim().len();
    Some(Section {
        range: from..to + line.trim_end_matches(['\n', '\r']).len(),
        body: body_from..body_to,
    })
}

/// The page without its chat section (read by itself, `record::parse`, never twice) and
/// without withdrawn minutes left on it (never read).
pub fn without_chat_section(markdown: &str) -> String {
    let mut text = match chat_section(markdown) {
        Some(s) => format!("{}{}", &markdown[..s.range.start], &markdown[s.range.end..]),
        None => markdown.to_owned(),
    };
    // and withdrawn minutes left on the page (each withdrawal may have left some)
    while let Some(s) = withdrawn_section(&text) {
        text.replace_range(s.range, "");
    }
    text
}

/// The page's "Topics" heading line as it is written (for a patch above it).
pub fn topics_heading_line(markdown: &str) -> Option<String> {
    let ls: Vec<&str> = markdown.lines().collect();
    topics_heading(&ls).map(|i| ls[i].to_owned())
}

/// Whether the page has its result box.
pub fn has_box(markdown: &str) -> bool {
    markdown.lines().any(|l| clean(l).starts_with(BOX_TITLE))
}

/// Where the result box is in the page's Markdown: from its `:::success` line to the end of
/// the `:::` that closes it.
pub fn box_range(markdown: &str) -> Option<std::ops::Range<usize>> {
    let mut lines = Vec::new();
    let mut at = 0;
    for line in markdown.split_inclusive('\n') {
        lines.push((at, line));
        at += line.len();
    }
    let title = (1..lines.len()).find(|&i| {
        lines[i - 1].1.trim().starts_with(":::") && clean(lines[i].1).starts_with(BOX_TITLE)
    })?;
    let close = (title + 1..lines.len()).find(|&i| lines[i].1.trim() == ":::")?;
    let (to, line) = lines[close];
    Some(lines[title - 1].0..to + line.trim_end_matches(['\n', '\r']).len())
}

/// The page without its result box (it repeats the decisions) and without the template's
/// help (`:::info`): neither is read for decisions, tasks or topics. Other notices keep their
/// content (without their `:::` lines): what people wrote there counts.
pub fn without_box(markdown: &str) -> String {
    let markdown = &without_chat_section(markdown);
    let mut out = Vec::new();
    let mut in_notice = false;
    let mut notice: Vec<&str> = Vec::new();
    let ls: Vec<&str> = markdown.lines().collect();
    for (i, l) in ls.iter().copied().enumerate() {
        let t = l.trim();
        if in_notice {
            notice.push(l);
            if t == ":::" {
                let help = notice[0].trim() == ":::info";
                if !help && !notice.iter().any(|n| clean(n).starts_with(BOX_TITLE)) {
                    out.extend_from_slice(&notice[1..notice.len() - 1]);
                }
                notice.clear();
                in_notice = false;
            }
            continue;
        }
        if opens_notice(&ls, i) {
            in_notice = true;
            notice.push(l);
            continue;
        }
        out.push(l);
    }
    out.append(&mut notice);
    out.join("\n")
}

/// Chat minutes of the meeting, for its result box (docs/CHAT-MINUTES.md): their section is
/// on the page; of the page's topics without a result only those they postpone move on.
pub struct ChatBox<'a> {
    /// The minutes' postponed lines: the topics they name move on, the others do not.
    pub postponed: &'a [String],
}

/// Whether a postponed line of chat minutes names `topic`.
pub fn postponed_names(postponed: &[String], topic: &Topic) -> bool {
    postponed
        .iter()
        .any(|line| crate::minutes::same(line, &topic.title()))
}

/// A topic that chat minutes postponed and the page does not have: a block of its own for the
/// next page.
pub fn postponed_block(text: &str, from: NaiveDate, link: &str) -> String {
    format!(
        "### {}\n\n*{CARRIED_LINE} [plenum on {}]({link}). Postponed in the chat minutes.*\n\n{BACKGROUND}\n\n{OUTCOME}",
        literal(&plain_mentions(text)),
        describe_day(from)
    )
}

/// The result box (§4.4): what was decided (by topic) and discussed, what moves on, the tasks.
/// `decisions`: all of the page's, also those outside a topic.
#[cfg(test)]
pub fn result_box(decisions: &[String], topics: &[Topic], tasks: &[String]) -> String {
    result_box_with(decisions, topics, tasks, None)
}

/// [`result_box`] of a meeting with chat minutes: their link first; of the topics without a
/// result only those a postponed line names move on, the others are in the chat minutes.
#[cfg(test)]
pub fn result_box_with(
    decisions: &[String],
    topics: &[Topic],
    tasks: &[String],
    chat: Option<&ChatBox>,
) -> String {
    result_box_full(decisions, topics, tasks, chat, &Glance::default())
}

/// What else the box shows at a glance: the open questions, the information given and the
/// next plenum's agenda, as the minutes wrote them (marked lines only: nothing is guessed).
#[derive(Default, Debug, Clone, PartialEq)]
pub struct Glance {
    pub questions: Vec<String>,
    pub info: Vec<String>,
    pub next: Vec<String>,
}

impl Glance {
    /// From a record of minutes (the page's or the chat's).
    pub fn of(record: &crate::record::Record) -> Glance {
        use crate::record::Kind;
        let text =
            |k: Kind| -> Vec<String> { record.of(k).map(crate::record::with_topic).collect() };
        Glance {
            questions: text(Kind::Question),
            info: text(Kind::Info),
            next: record.next.clone(),
        }
    }

    /// Both, without a line twice.
    pub fn and(mut self, other: Glance) -> Glance {
        for (to, from) in [
            (&mut self.questions, other.questions),
            (&mut self.info, other.info),
            (&mut self.next, other.next),
        ] {
            for line in from {
                if !to.iter().any(|l| crate::minutes::same(l, &line)) {
                    to.push(line);
                }
            }
        }
        self
    }
}

/// A decision's line in the box: a compromise and a rejection by their own mark.
fn decision_item(topic: Option<&str>, d: &str) -> String {
    let (mark, text) = if let Some(rest) = d.strip_prefix("🤝 ") {
        ("🤝 Compromise", rest)
    } else if let Some(rest) = d.strip_prefix("❌ ") {
        ("❌ Rejected", rest)
    } else {
        ("✅ Decided", d)
    };
    let text = literal(&plain_mentions(text));
    match topic {
        Some(t) => format!("{} {t}: {text}", mark.split(' ').next().unwrap_or(mark)),
        None => format!("{mark}: {text}"),
    }
}

/// [`result_box_with`] and what else the minutes say at a glance (CHAT-MINUTES.md §6).
pub fn result_box_full(
    decisions: &[String],
    topics: &[Topic],
    tasks: &[String],
    chat: Option<&ChatBox>,
    glance: &Glance,
) -> String {
    let name = |t: &Topic| literal(&plain_mentions(&t.title()));
    let names = |r: Reading| -> Vec<String> {
        topics
            .iter()
            .filter(|t| t.reading == r)
            .map(&name)
            .collect()
    };
    let mut items: Vec<String> = Vec::new();
    let mut shown: Vec<&String> = Vec::new();
    for t in topics.iter().filter(|t| t.reading == Reading::Decided) {
        for d in &t.decisions {
            items.push(decision_item(Some(&name(t)), d));
            shown.push(d);
        }
    }
    for d in decisions.iter().filter(|d| !shown.contains(d)) {
        items.push(decision_item(None, d));
    }
    let discussed = names(Reading::Discussed);
    if !discussed.is_empty() {
        items.push(format!("💬 Discussed: {}", discussed.join(", ")));
    }
    let mut moved: Vec<String> = Vec::new();
    if let Some(c) = chat {
        let open: Vec<&Topic> = topics.iter().filter(|t| t.reading.carried()).collect();
        let (named, rest): (Vec<&Topic>, Vec<&Topic>) = open
            .into_iter()
            .partition(|t| postponed_names(c.postponed, t));
        moved.extend(named.iter().map(|t| format!("{} (postponed)", name(t))));
        moved.extend(
            (c.postponed.iter())
                .filter(|line| {
                    !topics
                        .iter()
                        .any(|t| postponed_names(&[(*line).clone()], t))
                })
                .map(|line| format!("{} (postponed)", literal(&plain_mentions(line)))),
        );
        if !rest.is_empty() {
            let rest: Vec<String> = rest.iter().map(|t| name(t)).collect();
            items.push(format!("📝 In the chat minutes: {}", rest.join(", ")));
        }
    } else {
        moved.extend(
            names(Reading::NotReached)
                .into_iter()
                .map(|n| format!("{n} (not reached)")),
        );
        moved.extend(
            names(Reading::NoResult)
                .into_iter()
                .map(|n| format!("{n} (no result written)")),
        );
    }
    if !moved.is_empty() {
        items.push(format!("⏭️ On the next page: {}", moved.join(", ")));
    }
    let check = names(Reading::Check);
    if !check.is_empty() {
        items.push(format!(
            "❓ Two \"Outcome\" lines, so not carried over (copy it to the next page if it is still open): {}",
            check.join(", ")
        ));
    }
    if !tasks.is_empty() {
        let tasks: Vec<String> = tasks.iter().map(|t| literal(&plain_mentions(t))).collect();
        items.push(format!("📌 Tasks: {}", tasks.join("; ")));
    }
    let lines = |v: &[String]| -> String {
        v.iter()
            .map(|l| literal(&plain_mentions(l)))
            .collect::<Vec<_>>()
            .join("; ")
    };
    if !glance.questions.is_empty() {
        items.push(format!("❓ Open questions: {}", lines(&glance.questions)));
    }
    if !glance.info.is_empty() {
        items.push(format!("ℹ️ Information: {}", lines(&glance.info)));
    }
    // the next plenum's agenda, but for what moves onto the next page already
    let postponed = chat.map_or(&[][..], |c| c.postponed);
    let next: Vec<String> = (glance.next.iter())
        .filter(|n| !postponed.iter().any(|p| crate::minutes::same(p, n)))
        .cloned()
        .collect();
    if !next.is_empty() {
        items.push(format!("🗓️ Next plenum: {}", lines(&next)));
    }
    if items.is_empty() {
        items.push("Nothing was written down.".to_owned());
    }
    let mut text = format!(
        ":::success\n**{BOX_TITLE}** (filled in by the bot when the minutes were closed)\n\n"
    );
    for i in items {
        text.push_str(&format!("- {i}\n"));
    }
    text.push_str(":::");
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The section's end line is found by its words: with the emoji as Outline may give it
    /// back (without its variation selector, or escaped), not by a sentence that only quotes
    /// it.
    #[test]
    fn the_sections_end_line_is_found_whatever_became_of_its_emoji() {
        let notice = ":::info\n📥 Posted in Matrix on 16 November 2026 at 10:12 · [View in Matrix](https://matrix.to/#/!r:x/$e)\n:::";
        let written = section(notice, "Bins: yellow ones");
        let variants = [
            written.clone(),
            written.replace('\u{fe0f}', ""),
            written
                .replace("⬆️ End", "⬆ End")
                .replace("(please", "\\(please"),
            written.replace("⬆️ ", ""),
        ];
        for text in variants {
            let s = chat_section(&text).unwrap_or_else(|| panic!("not found: {text}"));
            assert_eq!(&text[s.body], "Bins: yellow ones", "{text}");
            assert_eq!(s.range, 0..text.len(), "{text}");
        }
        // a sentence about the line is not the line
        let quoted = written.replace(
            SECTION_END,
            "Ben asked what \"End of the minutes from Matrix (please leave this line).\" means",
        );
        assert!(chat_section(&quoted).is_none(), "{quoted}");
        assert!(!is_section_end("End of the minutes"));
    }

    fn page() -> String {
        format!(
            "\
**House plenum** · Sunday, 16 November 2026, 19:00

{RESULT_MARKER}

## Topics

:::info
- New topic: type ### and a space, then the title. Last line: Result:
:::

### Washing machine

**From:** Anna

It is broken. Proposal: a new one.

- Ben: repair it?

**Result:** We talked.\\nDecision: we buy a new one

### Bike cellar

Too full.

**Result:**

### Garden

Notes only, no result line.

### Party

**Result:** fine

* Result: again

{TOPIC_MARKER}

## Tasks

- [ ] Anna: order it
"
        )
    }

    #[test]
    fn shift_enter_and_empty_paragraphs_split_into_lines() {
        assert_eq!(lines("a\\nb\n\\\nc\\\\nd"), ["a", "b", "", "c\\\\nd"]);
    }

    #[test]
    fn a_page_is_read_as_topics() {
        let t = topics(&page());
        let got: Vec<(String, Reading)> = t.iter().map(|t| (t.title(), t.reading)).collect();
        assert_eq!(
            got,
            [
                ("Washing machine".to_owned(), Reading::Decided),
                ("Bike cellar".to_owned(), Reading::NotReached),
                ("Garden".to_owned(), Reading::NoResult),
                ("Party".to_owned(), Reading::Check),
            ]
        );
        assert_eq!(t[0].decisions, ["we buy a new one"]);
        assert_eq!(t[1].preparation, ["Too full."]);
        // the marker after the last topic is no result, the help is no topic
        assert!(t
            .iter()
            .all(|t| !t.preparation.iter().any(|l| l.contains('➕'))));
    }

    #[test]
    fn the_first_headings_level_is_the_topics_level() {
        let page = "## Topics\n\n## Bins\n\n### Background\n\nOld.\n\n**Result:**\n\n## Aufgaben\n\n## Garden\n";
        let t = topics(page);
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].reading, Reading::NotReached);
        assert!(t[0].preparation.contains(&"### Background".to_owned()));
        // a bigger heading among the topics is a topic too, and ends nothing
        let page =
            "## Topics\n\n### A\n\nResult:\n\n# B\n\nResult: ok\n\n### C\n\nResult:\n\n## Tasks\n";
        let got: Vec<(String, Reading)> = topics(page)
            .iter()
            .map(|t| (t.title(), t.reading))
            .collect();
        assert_eq!(
            got,
            [
                ("A".to_owned(), Reading::NotReached),
                ("B".to_owned(), Reading::Discussed),
                ("C".to_owned(), Reading::NotReached),
            ]
        );
        // a topic named like a task list is a topic
        assert_eq!(
            topics("## Topics\n\n### Tasks for the garden\n\nResult:\n").len(),
            1
        );
    }

    #[test]
    fn german_labels_and_results_on_the_same_line() {
        let page = "## Themen\n\n### Müll\n\n* **Ergebnis:** vertagt auf Januar\n\n### Hof\n\nErgebnis:\n\nBeschluss: Bank kaufen\n\n### Tor\n\nResult: Decision: it gets a lock\n";
        let t = topics(page);
        // (put off until January: it comes onto the next page; until 2026-12-03 a result
        // that said more than the one word read as discussed and the topic was dropped)
        assert_eq!(t[0].reading, Reading::NotReached);
        assert_eq!(t[0].result, ["vertagt auf Januar"]);
        assert_eq!(t[1].reading, Reading::Decided);
        assert_eq!(t[2].reading, Reading::Decided);
        assert_eq!(t[2].decisions, ["it gets a lock"]);
        assert_eq!(
            crate::protocol::extract(page).decisions,
            ["Bank kaufen", "it gets a lock"]
        );
    }

    #[test]
    fn a_page_without_topics_has_none() {
        assert!(topics("## Agenda\n\n* Bins\n\n## Minutes\n\n### Bins\n\nResult:\n").is_empty());
        assert!(!has_topics(
            "## Agenda\n\n➕ New items from the chat (!top) go here.\n"
        ));
        assert!(has_topics(&page()));
    }

    #[test]
    fn a_carried_topic_keeps_its_preparation_and_drops_tasks_and_mentions() {
        let topic = Topic {
            // as Outline gives it back: the escape of `_` dropped
            heading: "Bike @[Cara](mention://1/user/2) _now_".into(),
            reading: Reading::NoResult,
            preparation: vec![
                "Too full, the snake_case sign.".into(),
                String::new(),
                "* [ ] count the bikes".into(),
                "*Carried over from the* [*plenum on 1 Nov*](x)*.*".into(),
            ],
            decisions: Vec::new(),
            result: Vec::new(),
        };
        let b = carried_block(
            &topic,
            NaiveDate::from_ymd_opt(2026, 11, 16).unwrap(),
            "https://w/doc/a",
        );
        assert!(
            b.starts_with("### Bike @Cara \\_now\\_\n\n*Carried over from the [plenum on "),
            "{b}"
        );
        assert!(b.contains("no \"Outcome\" line"), "{b}");
        assert!(b.contains("snake\\_case"), "{b}");
        assert!(b.contains("- count the bikes"), "{b}");
        assert!(!b.contains("[ ]"), "{b}");
        // what it is about under its label, the result's label empty at the end
        assert!(
            b.contains("delete it here*\n\n**Background**\n\nToo full"),
            "{b}"
        );
        assert!(b.ends_with("\n\n**Outcome**"), "{b}");
        // (a topic that has the label keeps its one)
        let labelled = Topic {
            preparation: vec!["**Background**".into(), String::new(), "Too full.".into()],
            ..topic.clone()
        };
        let again = carried_block(
            &labelled,
            NaiveDate::from_ymd_opt(2026, 11, 16).unwrap(),
            "https://w/doc/a",
        );
        assert_eq!(again.matches("**Background**").count(), 1, "{again}");
        // who brought it in stays first, and the line that put it off does not put it off
        // again on the next page
        let put_off = Topic {
            reading: Reading::NotReached,
            preparation: vec![
                "**From:** Anna (from the chat)".into(),
                String::new(),
                "Too full.".into(),
                "⏳ Deferred: until the cellar is dry".into(),
                "**Vertagt**".into(),
            ],
            ..topic.clone()
        };
        let b = carried_block(
            &put_off,
            NaiveDate::from_ymd_opt(2026, 11, 16).unwrap(),
            "https://w/doc/a",
        );
        assert!(
            b.contains("a).*\n\n**From:** Anna (from the chat)\n\n**Background**\n\nToo full.\nPostponed last time: until the cellar is dry\n\n**Outcome**"),
            "{b}"
        );
        let next = topics(&format!("## Topics\n\n{b}\n"));
        assert_eq!(next[0].reading, Reading::NotReached);
        // (with a result at the next plenum it is done, not put off by the old line)
        let done = topics(&format!("## Topics\n\n{b}\n\nWe moved the bikes.\n"));
        assert_eq!(done[0].reading, Reading::Discussed, "{done:?}");
        // read again on the next page: not reached, the old line gone, the same title
        let page = format!("## Topics\n\n{b}\n");
        let again = topics(&page);
        assert_eq!(again[0].reading, Reading::NotReached);
        assert!(!again[0]
            .preparation
            .iter()
            .any(|l| l.contains("Carried over")));
        // found however Outline spells the heading back
        assert!(has_heading(
            "## Topics\n\n### Bike @Cara *now*\n",
            block_heading(&b)
        ));
        assert!(has_heading(
            "## Topics\n\n### Bike @Cara _now_\n",
            block_heading(&b)
        ));
        assert!(!has_heading("## Topics\n\n### Bike\n", block_heading(&b)));
    }

    #[test]
    fn a_topic_from_the_chat_is_text_and_decides_nothing() {
        let top = Top {
            text: format!("# Bins *now*\nDecision: yellow\nResult: done\n{TOPIC_MARKER}"),
            by: "Anna [x](y)".into(),
            at: Default::default(),
        };
        let b = topic_block(&top);
        assert!(
            b.starts_with("### Bins \\*now\\*\n\n**From:** Anna \\[x\\](y) (from the chat)"),
            "{b}"
        );
        assert!(b.contains("Proposal: yellow"), "{b}");
        assert!(b.contains("Item: Result: done"), "{b}");
        let page = format!("## Topics\n\n{b}\n\n{TOPIC_MARKER}\n");
        let t = topics(&page);
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].reading, Reading::NotReached, "{page}");
        assert!(crate::protocol::extract(&page).decisions.is_empty());
        // the marker in a topic's text is not a marker
        assert_eq!(page.lines().filter(|l| l.trim() == TOPIC_MARKER).count(), 1);
    }

    #[test]
    fn blocks_go_above_the_marker_or_at_the_end_of_the_topics() {
        let b = "### New\n\n**Result:**";
        let with = insert_block(&page(), b);
        let i = with.find("### New").unwrap();
        assert!(i < with.find(TOPIC_MARKER).unwrap() && i > with.find("### Party").unwrap());
        let without = insert_block("## Topics\n\n### A\n\n## Tasks\n", b);
        assert_eq!(
            without,
            "## Topics\n\n### A\n\n### New\n\n**Result:**\n\n## Tasks\n"
        );
        assert_eq!(end_of_topics(&without), Some("## Tasks"));
        let old = insert_block("## Agenda\n\n* x\n", b);
        assert!(old.ends_with(&format!("{TOPICS_HEADING}\n\n{b}\n")));
        assert_eq!(topics(&old).len(), 1);
    }

    #[test]
    fn the_box_says_what_came_of_it_and_is_read_once() {
        let text = page();
        let t = topics(&text);
        let all = crate::protocol::extract(&text).decisions;
        let mut decisions = all.clone();
        decisions.push("outside any topic".into());
        let b = result_box(&decisions, &t, &["Anna: order it".into()]);
        assert!(b.contains("- ✅ Washing machine: we buy a new one"), "{b}");
        assert!(b.contains("- ✅ Decided: outside any topic"), "{b}");
        assert!(
            b.contains("Bike cellar (not reached), Garden (no result written)"),
            "{b}"
        );
        assert!(b.contains("not carried over (copy it"), "{b}");
        let page = text.replace(RESULT_MARKER, &format!("\n\n{b}\n\n"));
        assert!(has_box(&page));
        assert!(!has_box(&text));
        let plain = without_box(&page);
        assert!(!plain.contains("Washing machine: we buy"));
        assert!(plain.contains("### Washing machine"));
        assert_eq!(crate::protocol::extract(&page).decisions, all);
        assert_eq!(topics(&page), t);
    }

    #[test]
    fn the_bots_blocks_go_in_at_the_pages_topics_level() {
        let page = "## Topics\n\n## Bins\n\nResult:\n\n## Tasks\n";
        assert_eq!(topics_level(page), 2);
        let b = "### New\n\n**Result:**";
        let with = insert_block(page, b);
        assert!(with.contains("## New\n"), "{with}");
        let got: Vec<String> = topics(&with).iter().map(|t| t.title()).collect();
        assert_eq!(got, ["Bins", "New"]);
        assert_eq!(topics_level("## Topics\n\n## Tasks\n"), 3);
        assert_eq!(topics_level("# Topics\n"), 2);
    }

    #[test]
    fn a_topic_named_tasks_is_a_topic_and_tasks_end_only_at_the_top() {
        let page =
            "## Topics\n\n### Tasks\n\nResult:\n\n### Bins\n\nResult:\n\n## Tasks\n\n### Bins\n";
        let got: Vec<String> = topics(page).iter().map(|t| t.title()).collect();
        assert_eq!(got, ["Tasks", "Bins"]);
        // a heading outside the topics is not a topic there already
        assert!(!has_heading(
            "## Topics\n\n### A\n\n#### Background\n",
            "### Background"
        ));
        assert!(has_heading(page, "### Bins"));
    }

    #[test]
    fn chat_text_starts_no_notice_and_a_lone_notice_line_hides_nothing() {
        let top = Top {
            text: "Bins\n:::warning look\nmore".into(),
            by: "Anna".into(),
            at: Default::default(),
        };
        let page = format!(
            "## Topics\n\n{}\n\n### Next\n\nResult:\n",
            topic_block(&top)
        );
        let t = topics(&page);
        assert_eq!(t.len(), 2, "{page}");
        assert_eq!(t[0].reading, Reading::NotReached);
        let lone = "## Topics\n\n### A\n\n:::warning\n\nResult:\n\n### B\n\nResult:\n";
        assert_eq!(topics(lone).len(), 2);
    }

    /// A page closed while the bot still made PDFs ends with a rule, [`PDF_LINE`] and the
    /// file's link. That line is still the bot's own: a chat section before it is found as it
    /// is, and one that lost its end line does not reach an end line behind it.
    #[test]
    fn the_pdf_line_of_a_page_closed_before_still_ends_a_section() {
        let notice = ":::info\n📥 Posted in Matrix on 16 November 2026 at 10:12\n:::";
        let sec = section(notice, "Decision: bins in the yard");
        let pdf =
            format!("---\n\n{PDF_LINE}\n\n[House plenum.pdf](/api/attachments.redirect?id=a1)");
        let page = format!("## Topics\n\n### Bins\n\n{sec}\n\n{pdf}");
        let s = chat_section(&page).expect("the section");
        assert_eq!(&page[s.range.clone()], sec);
        assert_eq!(&page[s.body], "Decision: bins in the yard");
        // its end line gone, another one further down (pasted there)
        let open = sec.replace(SECTION_END, "");
        let page = format!("## Topics\n\n{open}\n\n{pdf}\n\nNotes\n\n{SECTION_END}");
        assert_eq!(chat_section(&page), None);
        // without the PDF's line in between that end line would be taken for the section's
        let page = format!("## Topics\n\n{open}\n\nNotes\n\n{SECTION_END}");
        assert!(chat_section(&page).is_some());
    }

    #[test]
    fn a_carried_decision_nobody_took_is_a_proposal_again() {
        let topic = Topic {
            heading: "Bins".into(),
            reading: Reading::Decided,
            preparation: vec!["Decision: yellow ones".into()],
            decisions: vec!["yellow ones".into()],
            result: Vec::new(),
        };
        let b = carried_block(&topic, NaiveDate::from_ymd_opt(2026, 11, 1).unwrap(), "x");
        assert!(b.contains("Proposal: yellow ones"), "{b}");
        assert!(crate::protocol::extract(&b).decisions.is_empty());
    }

    #[test]
    fn a_decision_in_a_notice_decides_its_topic() {
        let page = "## Topics\n\n:::info\nResult: the help\n:::\n\n### Bins\n\n:::success\nDecision: yellow ones\n:::\n\n### Garden\n\nResult:\n";
        let t = topics(page);
        assert_eq!(t.len(), 2, "{t:?}");
        assert_eq!(t[0].reading, Reading::Decided, "{t:?}");
        assert!(!t[0].reading.carried());
        assert_eq!(t[0].decisions, ["yellow ones"]);
        assert!(t[1].reading.carried());
        assert_eq!(crate::protocol::extract(page).decisions, ["yellow ones"]);
        // the result box and the help are never read
        let boxed = format!("{}\n\n{page}", result_box(&["old".into()], &[], &[]));
        assert_eq!(crate::protocol::extract(&boxed).decisions, ["yellow ones"]);
        assert_eq!(topics(&boxed), t);
    }

    #[test]
    fn the_help_is_never_read_for_decisions_or_tasks() {
        let page = "## Topics\n\n:::info\nDecision: an example\n- [ ] an example task\n:::\n";
        assert_eq!(
            crate::protocol::extract(page),
            crate::protocol::Outcome::default()
        );
        // other notices people write stay in
        let note = "## Topics\n\n:::tip\nDecision: kept\n:::\n";
        assert_eq!(crate::protocol::extract(note).decisions, ["kept"]);
    }

    #[test]
    fn a_topics_result_on_a_page_with_the_old_people_row() {
        let page = "**House plenum**\n\n| Facilitation | Minutes | Present |\n|---|---|---|\n| Anna | Ben |  |\n\n## Topics\n\n### Bins\n\nToo many.\n\n**Result:** yellow ones\n\n* [ ] Ben: order them\n\n### Garden\n\nResult:\n\n## Tasks\n";
        let t = topics(page);
        assert_eq!(t[0].result, ["yellow ones", "* [ ] Ben: order them"]);
        assert!(t[1].result.is_empty());
    }

    #[test]
    fn a_page_is_read_by_the_markers_too() {
        let page = "## Topics\n\n### Dishwasher\n\nKitchen 3 has too many dishes.\n\n✅ One for kitchen 3\n\n⏳ The other kitchens later\n\n➡️ Ben: call the electrician\n\n### Projector\n\n⏳ Postponed: until spring\n\n### Party\n\n🤝 Music outside until 22:00\n\n❌ **Rejected:** a live band\n\n### Budget\n\n❓ Who keeps the cleaning budget?\n\n### Empty\n\n✅\n\n## Tasks\n";
        let t = topics(page);
        let r: Vec<(String, Reading)> = t.iter().map(|t| (t.title(), t.reading)).collect();
        assert_eq!(
            r,
            [
                ("Dishwasher".to_owned(), Reading::Decided),
                ("Projector".to_owned(), Reading::NotReached),
                ("Party".to_owned(), Reading::Decided),
                ("Budget".to_owned(), Reading::Discussed),
                ("Empty".to_owned(), Reading::NoResult),
            ]
        );
        let o = crate::protocol::extract(page);
        assert_eq!(
            o.decisions,
            [
                "One for kitchen 3",
                "🤝 Music outside until 22:00",
                "❌ a live band"
            ]
        );
        assert_eq!(o.tasks, ["Ben: call the electrician"]);
        // the result box repeats decisions with its own marks: not read twice
        let boxed = format!("{}\n\n{page}", result_box(&o.decisions, &t, &o.tasks));
        assert_eq!(crate::protocol::extract(&boxed).decisions, o.decisions);
    }

    /// A page with these topics (each a title and its lines as paragraphs).
    fn page_of(topics_: &[(&str, &[&str])]) -> String {
        let mut page = "**House plenum** · Sunday\n\n## Topics\n".to_owned();
        for (title, lines) in topics_ {
            page.push_str(&format!("\n### {title}\n"));
            for l in *lines {
                page.push_str(&format!("\n{l}\n"));
            }
        }
        page.push_str("\n## Tasks\n\nA task is a checklist item.\n");
        page
    }

    #[test]
    fn a_page_in_the_shape_the_house_writes_minutes_in_is_read() {
        let page = page_of(&[
            (
                "1. Bins",
                &[
                    "**Background**",
                    "The yellow bin is full by Thursday.",
                    "**Outcome**",
                    "✅ Approved: we buy a second yellow bin.",
                    "➡️ ToDo: Ben orders the bin",
                    "📌 Action: Cara asks the landlord",
                ],
            ),
            (
                "2. Garden party",
                &[
                    "**Background**",
                    "Who organises it?",
                    "**Discussion**",
                    "Nobody has time before spring.",
                    "**Outcome**",
                    "⏳ Deferred: the party waits until spring.",
                ],
            ),
            ("3. Tool shelf", &["**Background**", "**Outcome**"]),
            (
                "4. Stairs",
                &[
                    "**Background**",
                    "They are dirty.",
                    "**Outcome**",
                    "We talked.",
                ],
            ),
        ]);
        let t = topics(&page);
        let read: Vec<(String, Reading)> = t.iter().map(|t| (t.title(), t.reading)).collect();
        assert_eq!(
            read,
            [
                ("1. Bins".to_owned(), Reading::Decided),
                ("2. Garden party".to_owned(), Reading::NotReached),
                ("3. Tool shelf".to_owned(), Reading::NotReached),
                ("4. Stairs".to_owned(), Reading::Discussed),
            ]
        );
        assert_eq!(t[0].decisions, ["we buy a second yellow bin."]);
        assert_eq!(
            t[0].preparation,
            ["**Background**", "", "The yellow bin is full by Thursday."]
        );
        assert_eq!(t[3].result, ["We talked."]);
        let o = crate::protocol::extract(&page);
        assert_eq!(o.decisions, ["we buy a second yellow bin."]);
        assert_eq!(o.tasks, ["Ben orders the bin", "Cara asks the landlord"]);
        // Outline's Shift-Enter between the label and its lines (one paragraph) reads the same
        let soft = page
            .replace("**Outcome**\n\n✅", "**Outcome**\\n✅")
            .replace("bin.\n\n➡️", "bin.\\n➡️");
        assert_ne!(soft, page);
        assert_eq!(crate::protocol::extract(&soft), o);
        assert_eq!(topics(&soft)[0].reading, Reading::Decided);
        // and so does the text below a label alone: no part of the label
        let soft = page.replace(
            "**Background**\n\nThe yellow",
            "**Background**\\nThe yellow",
        );
        assert_ne!(soft, page);
        assert_eq!(
            topics(&soft)[0].preparation,
            ["**Background**", "The yellow bin is full by Thursday."]
        );
        assert_eq!(crate::protocol::extract(&soft), o);
        // (what follows "Task:" or "Decision:" after a Shift-Enter is what it says, as before)
        let o = crate::protocol::extract(&page_of(&[(
            "Bins",
            &["Task:\\nBen orders it", "Decision:\\nwe buy one"][..],
        )]));
        assert_eq!(
            (o.tasks, o.decisions),
            (
                vec!["Ben orders it".to_owned()],
                vec!["we buy one".to_owned()]
            )
        );
    }

    #[test]
    fn the_result_of_a_topic_is_found_under_every_word_and_way_of_writing_its_label() {
        for label in [
            "**Outcome**",
            "**Outcome:**",
            "Outcome:",
            "Outcome",
            "#### Outcome",
            "**Result:**",
            "Result:",
            "**Ergebnis**",
            "Ergebnis:",
            "**Fazit**",
            "Conclusion:",
            "* **Outcome**",
        ] {
            // empty: not reached; with a line below it: discussed, the line its result
            let empty = page_of(&[("Bins", &["Too many.", label])]);
            assert_eq!(topics(&empty)[0].reading, Reading::NotReached, "{label}");
            assert_eq!(topics(&empty)[0].preparation, ["Too many."], "{label}");
            let said = page_of(&[("Bins", &["Too many.", label, "We talked."])]);
            let t = &topics(&said)[0];
            assert_eq!(
                (t.reading, t.result.as_slice()),
                (Reading::Discussed, &["We talked.".to_owned()][..]),
                "{label}"
            );
            assert_eq!(
                crate::protocol::extract(&said),
                crate::protocol::Outcome::default(),
                "{label}"
            );
        }
        // the result on the label's line
        for line in [
            "Outcome: we talked",
            "**Outcome:** we talked",
            "**Outcome** we talked",
            "Ergebnis: we talked",
            "Fazit: we talked",
        ] {
            let page = page_of(&[("Bins", &[line])]);
            let t = &topics(&page)[0];
            assert_eq!(
                (t.reading, t.result.as_slice()),
                (Reading::Discussed, &["we talked".to_owned()][..]),
                "{line}"
            );
        }
        // a result that says only "not now" puts the topic on the next page
        for lines in [
            &["**Outcome**", "⏳ next time"][..],
            &["**Outcome**", "Postponed: until spring"],
            &["Outcome: postponed"],
            &["Ergebnis: vertagt"],
            &["**Vertagt**"],
            &["Vertagt: auf Januar"],
        ] {
            let page = page_of(&[("Bins", lines)]);
            assert_eq!(topics(&page)[0].reading, Reading::NotReached, "{lines:?}");
        }
    }

    #[test]
    fn decisions_and_tasks_of_a_page_are_read_however_they_are_written() {
        for line in [
            "Decision: we buy one",
            "**Decision:** we buy one",
            "* Decision: we buy one",
            "Beschluss: we buy one",
            "Approved: we buy one",
            "Decided: we buy one",
            "Beschlossen: we buy one",
            "Einstimmig beschlossen: we buy one",
            "[Decision] we buy one",
            "[Beschluss] we buy one",
            "Vereinbart: we buy one",
            "Wir haben beschlossen: we buy one",
            "We agreed: we buy one",
            "Decision 1: we buy one",
            "✅ we buy one",
            "✅ Approved: we buy one",
            "👍 we buy one",
            "Outcome: ✅ we buy one",
            "Result: Decision: we buy one",
            "**Outcome:** Approved: we buy one",
        ] {
            let page = page_of(&[("Bins", &[line])]);
            assert_eq!(
                crate::protocol::extract(&page).decisions,
                ["we buy one"],
                "{line}"
            );
            let t = &topics(&page)[0];
            assert_eq!(
                (t.reading, t.decisions.as_slice()),
                (Reading::Decided, &["we buy one".to_owned()][..]),
                "{line}"
            );
        }
        for (line, want) in [
            ("Rejected: we buy one", "❌ we buy one"),
            ("Abgelehnt: we buy one", "❌ we buy one"),
            ("❌ we buy one", "❌ we buy one"),
            ("Compromise: we buy one", "🤝 we buy one"),
            ("🤝 we buy one", "🤝 we buy one"),
        ] {
            let page = page_of(&[("Bins", &[line])]);
            assert_eq!(crate::protocol::extract(&page).decisions, [want], "{line}");
        }
        for line in [
            "Task: Ben orders it",
            "ToDo: Ben orders it",
            "To-Do: Ben orders it",
            "**ToDo:** Ben orders it",
            "TODO Ben orders it",
            "Aufgabe: Ben orders it",
            "Action item: Ben orders it",
            "➡️ Ben orders it",
            "➡️ ToDo: Ben orders it",
            "📌 Action: Ben orders it",
            "* [ ] Ben orders it",
            "Outcome: ➡️ Ben orders it",
        ] {
            let page = page_of(&[("Bins", &[line])]);
            let o = crate::protocol::extract(&page);
            assert_eq!(
                (o.tasks.as_slice(), o.decisions.len()),
                (&["Ben orders it".to_owned()][..], 0),
                "{line}"
            );
            // a marked or labelled task is something that came of the topic: it is not
            // carried as not reached (an open checklist item alone is: people prepare a
            // topic with them, and the item is carried as a point of it)
            let want = if line.starts_with("* [ ]") {
                Reading::NoResult
            } else {
                Reading::Discussed
            };
            assert_eq!(topics(&page)[0].reading, want, "{line}");
        }
        // done is done
        for line in [
            "* [x] Ben orders it",
            "* [x] ToDo: Ben orders it",
            "Done: Ben orders it",
        ] {
            let page = page_of(&[("Bins", &[line])]);
            assert_eq!(
                crate::protocol::extract(&page),
                crate::protocol::Outcome::default(),
                "{line}"
            );
        }
    }

    #[test]
    fn a_list_under_a_label_is_what_the_label_says() {
        let page = page_of(&[(
            "Bins",
            &[
                "**Background**",
                "* too many",
                "* too small",
                "**Outcome**",
                "**Decisions**",
                "* we buy one\n* 🤝 a small one for now\n  * from the cash box",
                "**Tasks**",
                "* Ben: orders it\n* [x] Cara: asks\n* [ ] Dan: pays\n* ➡️ Eve: fetches it",
                "Later we talked about the garden.",
                "* the garden is fine",
            ],
        )]);
        let o = crate::protocol::extract(&page);
        assert_eq!(o.decisions, ["we buy one", "🤝 a small one for now"]);
        assert_eq!(o.tasks, ["Ben: orders it", "Dan: pays", "Eve: fetches it"]);
        let t = &topics(&page)[0];
        assert_eq!(t.reading, Reading::Decided);
        assert_eq!(t.decisions, o.decisions);
        // the same with other words, a colon, a heading; the page's own "Tasks" at its end
        let page = page_of(&[(
            "Bins",
            &[
                "Beschlüsse:",
                "* we buy one",
                "#### To-Dos",
                "* Ben: orders it",
            ],
        )])
        .replace(
            "A task is a checklist item.\n",
            "A task is a checklist item.\n\n* Cara: asks\n",
        );
        let o = crate::protocol::extract(&page);
        assert_eq!(o.decisions, ["we buy one"]);
        assert_eq!(o.tasks, ["Ben: orders it", "Cara: asks"]);
        // nothing: "none", an empty list, a list that is not right under the label's
        for lines in [
            &["**Decisions**", "* none"][..],
            &["**Decisions**", "* -"],
            &[
                "Tasks:",
                "Nobody had time.",
                "Ben said so.",
                "* and Cara too",
            ],
            // a point that is only a word is no label: the points beside it are no tasks
            &["* Aufgaben\n* Finanzen\n* Garten"],
            // a sentence that starts with a word in bold
            &[
                "**Decisions.** Start a line with the word Decision.",
                "* like this",
            ],
            &["**Tasks** are written as a checklist.", "* like this"],
        ] {
            let page = page_of(&[("Bins", lines)]);
            let o = crate::protocol::extract(&page);
            assert!(o.decisions.is_empty(), "{lines:?}: {o:?}");
            assert!(o.tasks.is_empty(), "{lines:?}: {o:?}");
        }
    }

    #[test]
    fn a_topic_from_the_chat_decides_nothing_whatever_its_words() {
        let top = Top {
            text: "Beschlüsse\n- we buy one\nTasks:\n- Ben: orders it\n✅ a deal\nToDo: Cara asks\nApproved: all of it\n[Decision] this too\nOutcome: ✅ and this\n**Outcome**".into(),
            by: "Anna".into(),
            at: chrono::Utc::now(),
        };
        let block = topic_block(&top);
        assert!(
            block.starts_with(
                "### Item: Beschlüsse\n\n**From:** Anna (from the chat)\n\n**Background**\n\n"
            ),
            "{block}"
        );
        assert!(block.ends_with("\n\n**Outcome**"), "{block}");
        let page = format!("## Topics\n\n{block}\n\n## Tasks\n");
        assert_eq!(
            crate::protocol::extract(&page),
            crate::protocol::Outcome::default(),
            "{block}"
        );
        let t = topics(&page);
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].reading, Reading::NotReached, "{block}");
        // the plain one: its label for what it is about, its text, the result's label
        let top = Top {
            text: "Bins\nToo many of them.".into(),
            by: "Anna".into(),
            at: chrono::Utc::now(),
        };
        assert_eq!(
            topic_block(&top),
            "### Bins\n\n**From:** Anna (from the chat)\n\n**Background**\n\nToo many of them.\n\n**Outcome**"
        );
    }

    /// A topic's title is a title, whatever its words: the points people wrote under a topic
    /// named "Aufgaben" or "Beschlüsse" (on a page made by production, with "**Result:**")
    /// are no tasks or decisions, as `topics` reads it too. A label below a topic's heading,
    /// and the page's own "## Tasks", still make their points what they say.
    #[test]
    fn a_topic_named_like_a_label_is_a_topic() {
        let page = page_of(&[
            (
                "Aufgaben",
                &[
                    "* Ben: wir sollten den Putzplan tauschen",
                    "* Müll",
                    "**Result:**",
                ][..],
            ),
            (
                "Beschlüsse",
                &["* die vom letzten Mal sind online", "**Result:**"],
            ),
            ("Todos", &["Was ist offen?", "* Keller", "**Outcome**"]),
            ("Bins", &["**Outcome**", "#### Tasks", "* Ben orders them"]),
        ]);
        let page = page.replace(
            "A task is a checklist item.",
            "A task is a checklist item.\n\n* Cara: asks the landlord",
        );
        let o = crate::protocol::extract(&page);
        assert!(o.decisions.is_empty(), "{o:?}");
        assert_eq!(o.tasks, ["Ben orders them", "Cara: asks the landlord"]);
        let t = topics(&page);
        assert_eq!(t[0].title(), "Aufgaben");
        assert_eq!(t[0].reading, Reading::NotReached);
        assert_eq!(t[1].reading, Reading::NotReached);
        // at a deeper level than the first topic it is a part of the topic above
        let deeper = page_of(&[("Bins", &["**Outcome**", "fine"][..])]).replace(
            "## Tasks\n",
            "#### Aufgaben\n\n* Ben orders them\n\n## Tasks\n",
        );
        assert_eq!(crate::protocol::extract(&deeper).tasks, ["Ben orders them"]);
    }

    /// The bot writes "**Outcome**" on a line of its own: what people write below it is
    /// often one word. "Vertagt" there puts the topic off as "Outcome: vertagt" does.
    #[test]
    fn a_result_that_says_only_later_below_its_label_is_not_reached() {
        for result in [
            &["**Outcome**", "Vertagt"][..],
            &["**Outcome**", "später."],
            &["**Outcome**", "* next time"],
            &["Ergebnis:", "Vertagt!"],
            &["**Result:**", "postponed"],
        ] {
            let t = topics(&page_of(&[("Bins", result)]));
            assert_eq!(t[0].reading, Reading::NotReached, "{result:?}");
        }
        // put off, and why, until when, or what happens until then: still put off (the
        // owner's word of 2026-12-03; a topic that comes onto the next page once too often
        // is deleted there, one that does not come is lost)
        for result in [
            &["**Outcome**", "Vertagt", "but Ben asks the landlord first"][..],
            &["**Outcome**", "Vertagt auf Januar, Ben fragt vorher"],
            &["**Outcome**", "vertagt, zu wenige da"],
            &["**Outcome**", "Postponed until spring."],
            &["**Outcome**", "Deferred to the next plenum"],
            &["**Outcome**", "später, wenn mehr da sind"],
            &["**Outcome**", "Nächstes Plenum"],
            &["**Outcome**", "keine Zeit mehr"],
            &["**Outcome**", "ran out of time"],
            &["Outcome: postponed until spring"],
            &["Ergebnis: verschoben wegen Zeit"],
            &["* **Ergebnis:** nicht besprochen, keine Zeit"],
            &["Beschluss: vertagt"],
            &["Decision: postponed until spring"],
            &["**Outcome**", "Beschluss: vertagt auf Januar"],
            &[
                "**Outcome**",
                "✅ Decision: next time, when more of us are here",
            ],
            &["**Outcome**", "Decision: pending"],
        ] {
            let page = page_of(&[("Bins", result)]);
            let t = topics(&page);
            assert_eq!(t[0].reading, Reading::NotReached, "{result:?}");
            assert!(t[0].decisions.is_empty(), "{result:?}");
            assert_eq!(
                crate::protocol::extract(&page),
                crate::protocol::Outcome::default(),
                "{result:?}"
            );
        }
        // a result that only begins like it, or says it later on
        for result in [
            &[
                "**Outcome**",
                "Verschoben wurde nur das Regal, der Rest bleibt.",
            ][..],
            &["**Outcome**", "Später Nachmittag passt allen."],
            &[
                "**Outcome**",
                "Postponed meetings are announced in the room.",
            ],
            &["**Outcome**", "We talked for an hour.", "Later we go on."],
            &["Outcome: next time everybody brings a cup"],
        ] {
            let t = topics(&page_of(&[("Bins", result)]));
            assert_eq!(t[0].reading, Reading::Discussed, "{result:?}");
        }
        // a decision that has the words in it is one
        for (result, decision) in [
            (
                &["Decision: Next time everybody brings a cup"][..],
                "Next time everybody brings a cup",
            ),
            (
                &["Beschluss: Später kaufen wir ein zweites"],
                "Später kaufen wir ein zweites",
            ),
            (
                &["✅ Verschoben wird der Putztag, nicht das Plenum"],
                "Verschoben wird der Putztag, nicht das Plenum",
            ),
        ] {
            let page = page_of(&[("Bins", result)]);
            assert_eq!(crate::protocol::extract(&page).decisions, [decision]);
            assert_eq!(topics(&page)[0].reading, Reading::Decided, "{result:?}");
        }
    }

    /// A decision that goes on after a Shift-Enter is one decision in the box: the topics
    /// are read from the same lines as the page's decisions (`protocol::extract`).
    #[test]
    fn a_decision_continued_after_shift_enter_is_in_the_box_once() {
        let page = page_of(&[(
            "Bins",
            &["**Outcome**", "Decision: we buy one\\nfrom the cash box"][..],
        )]);
        let o = crate::protocol::extract(&page);
        let t = topics(&page);
        assert_eq!(o.decisions, ["we buy one from the cash box"]);
        assert_eq!(t[0].decisions, o.decisions);
        let b = result_box(&o.decisions, &t, &o.tasks);
        assert_eq!(b.matches("we buy one").count(), 1, "{b}");
    }

    /// A topic carried on is not read for its tasks again on the next page: they were read at
    /// this close and go on in the open tasks, where they are ticked off; read again from the
    /// carried topic, a task ticked there would open again at every close. The same as for a
    /// checkbox, for a line with ➡️ or "ToDo:" and for the points under "Tasks".
    #[test]
    fn a_carried_topics_tasks_are_not_tasks_again() {
        let page = page_of(&[(
            "Bins",
            &[
                "**Background**",
                "➡️ Ben: get two offers",
                "ToDo: Cara asks the landlord",
                "- [ ] Dan counts the bins",
                "**Tasks**",
                "* Eve measures the yard",
                "**Outcome**",
            ][..],
        )]);
        // (the list under "Tasks" stands in what the topic is about: no task, as it is none
        // on the next page)
        let before = crate::protocol::extract(&page).tasks;
        assert_eq!(
            before,
            [
                "Ben: get two offers",
                "Cara asks the landlord",
                "Dan counts the bins"
            ]
        );
        let t = topics(&page);
        assert_eq!(t[0].reading, Reading::NotReached);
        let b = carried_block(
            &t[0],
            NaiveDate::from_ymd_opt(2026, 11, 16).unwrap(),
            "https://w/doc/a",
        );
        let next = format!("## Topics\n\n{b}\n\n## Tasks\n");
        assert!(crate::protocol::extract(&next).tasks.is_empty(), "{b}");
        for words in [
            "Ben: get two offers",
            "Cara asks the landlord",
            "Dan counts",
            "Eve measures",
        ] {
            assert!(b.contains(words), "{words}: {b}");
        }
        assert_eq!(topics(&next)[0].reading, Reading::NotReached, "{b}");
    }

    /// What stands in a topic above its result's label is what the topic is about: a list
    /// under a label there ("Decisions so far", "Tasks from last year") is no decision and
    /// no task of this meeting, in the topic's reading and in the page's lists alike. Below
    /// the result's label, and in a topic that has no such labels, it is what the label says.
    #[test]
    fn a_list_under_a_label_in_what_a_topic_is_about_is_not_read() {
        for (about, outcome) in [
            ("**Background**", "**Outcome**"),
            ("**Hintergrund**", "**Ergebnis**"),
            ("Hintergrund:", "Ergebnis:"),
            ("**Kontext**", "#### Fazit"),
            ("**Background**", "**Result:**"),
        ] {
            let page = page_of(&[(
                "Keller",
                &[
                    about,
                    "Was bisher war.",
                    "**Entscheidungen**",
                    "* 2019: er wird Lager\n* 2021: er bleibt Lager",
                    "Aufgaben:",
                    "* Ben wollte fragen",
                    "#### Tasks",
                    "* Cara wanted to ask",
                    outcome,
                    "**Beschlüsse**",
                    "* wir räumen ihn aus",
                    "Aufgaben:",
                    "* Dan bestellt den Container",
                ],
            )]);
            let o = crate::protocol::extract(&page);
            assert_eq!(o.decisions, ["wir räumen ihn aus"], "{about}");
            assert_eq!(o.tasks, ["Dan bestellt den Container"], "{about}");
            let t = &topics(&page)[0];
            assert_eq!(t.decisions, o.decisions, "{about}");
            assert_eq!(t.reading, Reading::Decided, "{about}");
            // without the result's label the background's label alone says so
            let page = page.replace(&format!("\n{outcome}\n"), "\n");
            let o = crate::protocol::extract(&page);
            assert_eq!(o, crate::protocol::Outcome::default(), "{about}: {page}");
            assert!(topics(&page)[0].decisions.is_empty(), "{about}");
        }
        // a line that says itself what it is counts wherever it stands, as it did
        let page = page_of(&[(
            "Keller",
            &[
                "**Background**",
                "Decision: we clear it",
                "➡️ Dan orders the skip",
                "* [ ] Eve asks the neighbours",
                "**Outcome**",
            ],
        )]);
        let o = crate::protocol::extract(&page);
        assert_eq!(o.decisions, ["we clear it"]);
        assert_eq!(o.tasks, ["Dan orders the skip", "Eve asks the neighbours"]);
        // a topic without these labels, the way people write minutes by hand
        let page = page_of(&[(
            "Keller",
            &[
                "Wir haben lange geredet.",
                "**Beschlüsse**",
                "* wir räumen ihn aus",
                "**Aufgaben**",
                "* Dan bestellt den Container",
            ],
        )]);
        let o = crate::protocol::extract(&page);
        assert_eq!(o.decisions, ["wir räumen ihn aus"]);
        assert_eq!(o.tasks, ["Dan bestellt den Container"]);
        assert_eq!(topics(&page)[0].decisions, o.decisions);
        // the next topic starts anew
        let page = page_of(&[
            ("Keller", &["**Hintergrund**", "zu voll"][..]),
            ("Garten", &["**Beschlüsse**", "* wir pflanzen Tomaten"]),
        ]);
        assert_eq!(
            crate::protocol::extract(&page).decisions,
            ["wir pflanzen Tomaten"]
        );
    }

    /// The forms and words taken out on 2026-12-03 are read for nothing on a page too: a
    /// label and a dash, a label in round brackets, words said of other things as often,
    /// "not now" words as labels, and "nothing" with its reason.
    #[test]
    fn what_was_taken_out_is_read_for_nothing_on_a_page() {
        for line in [
            "Decision – we buy one",
            "Beschluss - wir kaufen eine",
            "Entscheidung – ob wir einen Rasenmäher kaufen",
            "Approved - by the landlord? We don't know yet.",
            "(Decision) making is hard, said Ben.",
            "(ToDo) Ben asks",
            "Todo – Ben asks",
            "Resolved: the heating works again",
            "Accepted: 3 new members",
            "Passed: the hat for the cash box",
            "Entscheid: liegt bei der Hausverwaltung",
            "Verabschiedet: Anna zieht im Januar aus",
            "Follow-up: Ben said it was fine",
            "Auftrag: Hausverwaltung hat den Keller geräumt",
            "Next steps: see you in January",
            "Nächste Schritte: wir sehen uns im Januar",
            "Action: none yet, we wait for the landlord",
            "Aufgabe: keine, wir warten auf den Vermieter",
            "Decision: none, we talk again",
            "1. Begrüßung\n2. Beschluss – Kellerfarbe\n3. Aufgaben – Verteilung",
        ] {
            let page = page_of(&[("Bins", &["**Outcome**", line])]);
            assert_eq!(
                crate::protocol::extract(&page),
                crate::protocol::Outcome::default(),
                "{line}"
            );
            let t = &topics(&page)[0];
            assert!(t.decisions.is_empty(), "{line}");
            // (it is text below the result's label: the topic was talked about)
            assert_eq!(t.reading, Reading::Discussed, "{line}");
        }
        // "not now" words with a colon put nothing off and name no topic for the next page
        for line in [
            "Nächstes Mal: bitte Tassen mitbringen",
            "Später: Kuchen in der Küche",
            "Next time: bring cups",
            "On hold: the shelf",
        ] {
            let page = page_of(&[("Bins", &["We talked.", line])]);
            assert_eq!(topics(&page)[0].reading, Reading::NoResult, "{line}");
            let page = page_of(&[("Bins", &["**Outcome**", "We talked.", line])]);
            assert_eq!(topics(&page)[0].reading, Reading::Discussed, "{line}");
        }
    }

    /// The points of a list typed after a label alone and a Shift-Enter are its points, not
    /// a part of the label's line: "Aufgaben:" then "* Ben bestellt" and "* Cara fragt" are
    /// two tasks, not the one task "Ben bestellt * Cara fragt" (`protocol::joined_lines`).
    #[test]
    fn a_list_after_shift_enter_below_a_label_is_its_points() {
        for (label, decisions, tasks) in [
            ("Aufgaben:", &[][..], &["Ben bestellt", "Cara fragt"][..]),
            ("**Tasks**", &[], &["Ben bestellt", "Cara fragt"]),
            ("**Decisions**", &["Ben bestellt", "Cara fragt"], &[]),
        ] {
            let page = page_of(&[(
                "Keller",
                &[
                    "**Outcome**",
                    &format!("{label}\\n* Ben bestellt\\n* Cara fragt"),
                ][..],
            )]);
            let o = crate::protocol::extract(&page);
            assert_eq!(o.decisions, decisions, "{label}");
            assert_eq!(o.tasks, tasks, "{label}");
            assert_eq!(topics(&page)[0].decisions, o.decisions, "{label}");
        }
        // what follows "Task:" after a Shift-Enter is still the task, as before
        let page = page_of(&[("Keller", &["Task:\\nBen orders it"][..])]);
        assert_eq!(crate::protocol::extract(&page).tasks, ["Ben orders it"]);
    }

    /// A topic named "Agenda …" (or a part of a topic under such a heading) is read by the
    /// page's lists as by its topics: the agenda the lists skip is the one outside the topics.
    #[test]
    fn a_topic_named_agenda_is_read_by_both_readers() {
        for page in [
            page_of(&[("Agenda des Sommerfests", &["✅ wir machen es kürzer"][..])]),
            page_of(&[(
                "Sommerfest",
                &[
                    "#### Agenda",
                    "* Essen",
                    "**Outcome**",
                    "✅ wir machen es kürzer",
                ][..],
            )]),
        ] {
            let o = crate::protocol::extract(&page);
            assert_eq!(o.decisions, ["wir machen es kürzer"], "{page}");
            assert_eq!(topics(&page)[0].decisions, o.decisions, "{page}");
        }
        // the agenda outside the topics is still no decision
        let page = page_of(&[("Keller", &["**Outcome**"][..])]).replace(
            "## Topics\n",
            "## Agenda\n\n* Decision: a proposal (Anna)\n\n## Topics\n",
        );
        assert!(
            crate::protocol::extract(&page).decisions.is_empty(),
            "{page}"
        );
    }

    /// A `!top` whose title is a decision, a task or a result on its line ("Beschluss: …")
    /// gets "Item: " in front of it as a label alone does: the page's topics go into the chat
    /// template as headings, where the title would be read as what it says.
    #[test]
    fn a_topic_from_the_chat_whose_title_is_a_decision_decides_nothing() {
        for (text, heading) in [
            (
                "Beschluss: Fahrradkeller umbauen?",
                "### Item: Beschluss: Fahrradkeller umbauen?",
            ),
            ("✅ we buy one", "### Item: ✅ we buy one"),
            ("ToDo: Ben asks", "### Item: ToDo: Ben asks"),
            ("Outcome: we talked", "### Item: Outcome: we talked"),
            ("Bins", "### Bins"),
            ("Bins: too many", "### Bins: too many"),
        ] {
            let top = Top {
                text: text.into(),
                by: "Anna".into(),
                at: chrono::Utc::now(),
            };
            let block = topic_block(&top);
            assert_eq!(block_heading(&block), heading, "{block}");
            let page = format!("## Topics\n\n{block}\n\n## Tasks\n");
            let titles: Vec<String> = topics(&page).iter().map(Topic::title).collect();
            let chat = crate::protocol::render_chat_template(
                crate::protocol::DEFAULT_CHAT_TEMPLATE,
                &crate::protocol::tests_plenum(),
                crate::schedule::MeetingKey(
                    chrono::NaiveDate::from_ymd_opt(2026, 11, 15)
                        .unwrap()
                        .and_hms_opt(19, 0, 0)
                        .unwrap(),
                ),
                &titles,
                &[],
            );
            let read = crate::record::parse(&chat, crate::record::Source::Chat).to_read();
            assert_eq!(read, Default::default(), "{chat}");
        }
    }
}
