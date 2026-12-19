//! Minutes posted in the chat, read as text (docs/CHAT-MINUTES.md): whether a message is
//! minutes, which day it names, the meeting it belongs to, its section for the wiki page, the labelled
//! lines (decisions, tasks, postponed topics, done tasks) and the bot's texts about it. Pure
//! functions; the flows are in `chat_flow.rs`.
//!
//! The labels here are for chat minutes only. The wiki's own readers (`protocol::extract`,
//! `page::topics`) keep their smaller set: a wider one would read existing pages differently.

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime};
use chrono_tz::Tz;

use crate::{
    protocol::strip_list_marker,
    schedule::MeetingKey,
    state::{Read, Taken},
};

/// The words a first line starts with (any case, after `#`, `*`, emoji and spaces).
const KEYWORDS: [&str; 7] = [
    "plenumsprotokoll",
    "plenumprotokoll",
    "kurzprotokoll",
    "ergebnisprotokoll",
    "protokoll",
    "minutes",
    "protocol",
];

/// The first line of minutes is a title, not a paragraph.
const FIRST_LINE_MAX: usize = 80;

/// Minutes have more than a title: this many further lines, or this many characters.
const MORE_LINES: usize = 3;
const MORE_CHARS: usize = 300;

/// Without a day in it, minutes belong to the latest meeting that started at most this long ago.
pub const LOOK_BACK_DAYS: i64 = 21;

/// A day without a year is the latest such day at most this long ago.
const DAY_WITHOUT_YEAR_DAYS: i64 = 60;

/// The message as typed: without a reply's quoted fallback.
fn own_text(body: &str) -> &str {
    mxbot_common::format::strip_reply_fallback(body)
}

/// The line without what comes before its first letter or digit (`#`, `*`, emoji, spaces).
fn lead(line: &str) -> &str {
    line.trim_start_matches(|c: char| !c.is_alphanumeric())
}

/// Whether `lower` starts with `word` as a whole word.
fn starts_with_word(lower: &str, word: &str) -> bool {
    lower
        .strip_prefix(word)
        .is_some_and(|rest| !rest.starts_with(char::is_alphabetic))
}

fn first_line(body: &str) -> Option<&str> {
    own_text(body)
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
}

/// Whether a message is minutes by itself (CHAT-MINUTES.md §3): its first line starts with one of the
/// [`KEYWORDS`], is short and asks nothing, and more follows (enough of it, or a labelled line).
pub fn is_minutes(body: &str) -> bool {
    let text = own_text(body);
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let Some(first) = lines.next() else {
        return false;
    };
    if first.chars().count() > FIRST_LINE_MAX || first.contains('?') {
        return false;
    }
    let lower = lead(first).to_lowercase();
    if !KEYWORDS.iter().any(|k| starts_with_word(&lower, k)) {
        return false;
    }
    let more = lines.count();
    let long = more >= MORE_LINES || text.trim().chars().count() >= MORE_CHARS;
    // something written into it: a template posted back unfilled (its headings, labels,
    // dashes and open tasks only) is no minutes
    (long || more >= 1) && record(text).substance > 0 && (long || read(text) != Read::default())
}

/// Whether the first line names a plenum (by its key or its name), for a room with several.
pub fn names_plenum(body: &str, key: &str, name: &str) -> bool {
    let Some(first) = first_line(body) else {
        return false;
    };
    let lower = first.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| c.is_whitespace() || c == ',' || c == ':')
        .collect();
    words.contains(&key.to_lowercase().as_str()) || lower.contains(&name.to_lowercase())
}

/// The text of `!minutes [key]` followed by a line break and the minutes: the minutes. Also
/// for an edit of such a message. Anything else as it is.
pub fn without_command<'a>(body: &'a str, keys: &[&str]) -> &'a str {
    let text = own_text(body);
    let Some((first, rest)) = text.split_once('\n') else {
        return text;
    };
    let mut words = first.split_whitespace();
    let is_command = words
        .next()
        .is_some_and(|w| w.eq_ignore_ascii_case("!minutes"))
        && words.all(|w| keys.contains(&w));
    if is_command {
        rest.trim_start_matches(['\r', '\n'])
    } else {
        text
    }
}

fn month(word: &str) -> Option<u32> {
    let w = word.trim_end_matches('.').to_lowercase();
    let months: [&[&str]; 12] = [
        &["jan", "januar", "january", "jänner"],
        &["feb", "februar", "february"],
        &["mar", "mär", "märz", "maerz", "march"],
        &["apr", "april"],
        &["mai", "may"],
        &["jun", "juni", "june"],
        &["jul", "juli", "july"],
        &["aug", "august"],
        &["sep", "sept", "september"],
        &["okt", "oct", "oktober", "october"],
        &["nov", "november"],
        &["dez", "dec", "dezember", "december"],
    ];
    (1..=12u32).find(|m| months[*m as usize - 1].contains(&w.as_str()))
}

/// A day as written: day, month, maybe the year.
type Written = (u32, u32, Option<i32>);

/// The days written in the message's first two lines, as written and as numbers.
fn days_written(body: &str) -> Vec<(String, Written)> {
    let lines: Vec<&str> = own_text(body)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(2)
        .collect();
    let words: Vec<String> = lines
        .iter()
        .flat_map(|l| l.split_whitespace())
        .map(|w| {
            w.trim_matches(|c: char| !(c.is_alphanumeric() || c == '.' || c == '-'))
                .to_owned()
        })
        .collect();
    let mut out = Vec::new();
    for (i, w) in words.iter().enumerate() {
        let found = match crate::commands::parse_when(std::slice::from_ref(w)) {
            Ok(Some(when)) => Some(((when.day, when.month, when.year), 1)),
            _ => {
                let day = w.trim_end_matches('.').parse::<u32>().ok();
                let m = words.get(i + 1).and_then(|n| month(n));
                day.zip(m).map(|(d, m)| {
                    let year = words.get(i + 2).and_then(|y| y.parse::<i32>().ok());
                    let year = year.filter(|y| (2000..=2100).contains(y));
                    ((d, m, year), if year.is_some() { 3 } else { 2 })
                })
            }
        };
        if let Some((day, n)) = found {
            out.push((words[i..i + n].join(" "), day));
        }
    }
    out
}

/// A day in the message's first two lines (CHAT-MINUTES.md §4): `15.11.`, `15.11.2026`, `2026-11-15`,
/// `15. November`. Without a year the latest such day not after `today`; a day after `today`
/// is none.
pub fn day_in(body: &str, today: NaiveDate) -> Option<NaiveDate> {
    days_written(body)
        .into_iter()
        .find_map(|(_, (day, m, year))| match year {
            Some(y) => NaiveDate::from_ymd_opt(y, m, day).filter(|d| *d <= today),
            None => [today.year(), today.year() - 1]
                .into_iter()
                .filter_map(|y| NaiveDate::from_ymd_opt(y, m, day))
                .find(|d| *d <= today && today - *d <= Duration::days(DAY_WITHOUT_YEAR_DAYS)),
        })
}

/// The day written in the first two lines when none of them is used (still to come, too far
/// back, no such day), as written; None when one is used or none is there. `filed`: the day
/// the minutes are filed for (moved there by hand: that day is used).
pub fn unused_day(body: &str, posted: NaiveDate, filed: NaiveDate) -> Option<String> {
    if day_in(body, posted).is_some() {
        return None;
    }
    days_written(body)
        .into_iter()
        .find(|(_, (d, m, _))| !(filed.day() == *d && filed.month() == *m))
        .map(|(written, _)| written)
}

/// The meeting minutes belong to (CHAT-MINUTES.md §4), of `meetings` (ID, start; neither cancelled nor
/// skipped): on `day` the one that has started (the latest of them), else the first that
/// day; without a day the latest that started at most [`LOOK_BACK_DAYS`] ago. None: filed by
/// the day.
pub fn meeting_for(
    day: Option<NaiveDate>,
    meetings: &[(String, MeetingKey)],
    now: NaiveDateTime,
) -> Option<String> {
    let mut sorted: Vec<&(String, MeetingKey)> = meetings.iter().collect();
    sorted.sort_by(|a, b| (a.1, &a.0).cmp(&(b.1, &b.0)));
    match day {
        Some(day) => {
            let on: Vec<&&(String, MeetingKey)> =
                sorted.iter().filter(|(_, s)| s.date() == day).collect();
            on.iter()
                .rev()
                .find(|(_, s)| s.0 <= now)
                .or(on.first())
                .map(|(id, _)| id.clone())
        }
        None => sorted
            .iter()
            .rev()
            .find(|(_, s)| s.0 <= now && now - s.0 <= Duration::days(LOOK_BACK_DAYS))
            .map(|(id, _)| id.clone()),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Block {
    Start,
    Blank,
    Text,
    List,
}

/// A line that opens a code block: a fence whose rest has no backtick ("```x```" is inline
/// code).
pub(crate) fn opens_fence(line: &str) -> bool {
    let t = line.trim();
    ["```", "~~~"]
        .iter()
        .any(|f| t.strip_prefix(f).is_some_and(|rest| !rest.contains('`')))
}

/// A line that closes a code block: a bare fence.
pub(crate) fn closes_fence(line: &str) -> bool {
    let t = line.trim();
    t.len() >= 3 && (t.chars().all(|c| c == '`') || t.chars().all(|c| c == '~'))
}

/// A link's target people may follow from the wiki: its destination alone (without a title,
/// spaces and `<`).
fn followable(url: &str) -> bool {
    let dest = url.trim_start_matches([' ', '<']);
    let dest = dest.split(char::is_whitespace).next().unwrap_or_default();
    let lower = dest.to_lowercase();
    ["http://", "https://", "mailto:"]
        .iter()
        .any(|s| lower.starts_with(s))
}

/// One line's links: mentions as their label, images as links, other schemes as text.
fn links(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(open) = rest.find('[') {
        let image = open > 0 && rest[..open].ends_with('!');
        let (before, tail) = rest.split_at(open);
        let parsed = tail[1..].split_once("](").and_then(|(label, after)| {
            let end = after.find(')')?;
            let url = &after[..end];
            let ok = !label.contains(['[', ']', '\n']);
            ok.then(|| (label, url, &after[end + 1..]))
        });
        let Some((label, url, after)) = parsed else {
            out.push_str(before);
            out.push('[');
            rest = &tail[1..];
            continue;
        };
        out.push_str(if image {
            &before[..before.len() - 1]
        } else {
            before
        });
        if followable(url) {
            out.push_str(&format!("[{label}]({url})"));
        } else {
            out.push_str(label);
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

fn is_list_line(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with('|') || strip_list_marker(t).1.len() != t.len()
}

/// The message's text as Markdown for its wiki copy (CHAT-MINUTES.md §2): a chat line
/// break is a line, so it becomes a paragraph break (list items and table rows stay
/// together); lines people indented below another line are list points
/// ([`crate::record::typed_indents`]); code blocks as they are; a line cannot open a notice; mentions keep their
/// label, images become links, links other than http, https and mailto become text.
///
/// `text` is without the reply's fallback already ([`page_lines`]): taken off a second time it
/// would take a quote the minutes start with after their title line.
pub fn to_wiki(text: &str) -> String {
    // typed indentation as list points, as the reader takes it (Markdown would show such
    // lines as code, or join them to the line above)
    let text = &crate::record::typed_indents(text);
    let mut out = String::new();
    let mut prev = Block::Start;
    let mut code = false;
    for line in text.trim().lines() {
        let line = line.trim_end();
        if code {
            out.push('\n');
            out.push_str(line);
            if closes_fence(line) {
                code = false;
                prev = Block::Text;
            }
            continue;
        }
        let fence = opens_fence(line);
        if line.trim().is_empty() {
            if prev != Block::Start {
                prev = Block::Blank;
            }
            continue;
        }
        let kind = if is_list_line(line) {
            Block::List
        } else {
            Block::Text
        };
        let sep = match (prev, kind) {
            (Block::Start, _) => "",
            (Block::List, Block::List) => "\n",
            _ => "\n\n",
        };
        out.push_str(sep);
        if fence {
            out.push_str(line);
            code = true;
            prev = Block::Text;
            continue;
        }
        let mut converted = links(line);
        if converted.trim_start().starts_with(":::") {
            let at = converted.len() - converted.trim_start().len();
            converted.insert(at, '\\');
        }
        // (nor can it be the line that ends the section)
        if crate::page::is_section_end(&converted) {
            converted = format!("`{}`", converted.trim());
        }
        out.push_str(&converted);
        prev = kind;
    }
    if code {
        out.push_str("\n```");
    }
    out
}

/// What the minutes say for the plenum's lists (CHAT-MINUTES.md §5): decisions (rejections
/// and compromises marked), tasks, postponed topics (and what the next plenum is to talk
/// about), done tasks. The reader is `record::parse`, the one for wiki pages too.
pub fn read(body: &str) -> Read {
    record(body).to_read()
}

/// The minutes as a document (`record::parse`), without a reply's quoted fallback.
pub fn record(body: &str) -> crate::record::Record {
    crate::record::parse(own_text(body), crate::record::Source::Chat)
}

/// A text compared loosely: lower case, letters and digits as words, without a "(since …)".
fn loose(text: &str) -> String {
    let text = match text.rfind("(since ") {
        Some(i) => &text[..i],
        None => text,
    };
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether `a` and `b` say the same (one contains the other, loosely): a postponed line and
/// a topic's title.
pub fn same(a: &str, b: &str) -> bool {
    let (a, b) = (loose(a), loose(b));
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    short.chars().count() >= 4 && format!(" {long} ").contains(&format!(" {short} "))
}

/// A done line must be this many words long to close a task it is only a part of.
const DONE_WORDS: usize = 3;

/// Whether a done line closes an open task: the same text (as a ticked checkbox of the
/// template has it), or one a part of the other with at least [`DONE_WORDS`] words. A name
/// alone ("Done: Anna") closes nothing: it would close every task of that person.
pub fn closes(done: &str, task: &str) -> bool {
    let (done, task) = (loose(done), loose(task));
    if done.is_empty() || task.is_empty() {
        return false;
    }
    if done == task {
        return true;
    }
    let (short, long) = if done.len() <= task.len() {
        (done, task)
    } else {
        (task, done)
    };
    short.split(' ').count() >= DONE_WORDS && format!(" {long} ").contains(&format!(" {short} "))
}

/// A text's exact hash (FNV-1a over its bytes, stable: it is kept in minutes.json).
pub fn exact(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// Whether two tasks are the same task (loosely equal, the "(since …)" aside).
pub fn same_task(a: &str, b: &str) -> bool {
    let (a, b) = (loose(a), loose(b));
    !a.is_empty() && a == b
}

/// The one reminder that no minutes came for a meeting (`link`: its page, not in a
/// confidential meeting).
pub fn nudge(plenum: &str, start: MeetingKey, link: Option<&str>) -> String {
    let mut text = format!(
        "📝 No minutes for **{plenum}** on {} yet. Post them here as a message whose first line \
         starts with \"Protokoll\" or \"Minutes\" (or answer the message that has them with \
         `!minutes`), or write them on the page",
        crate::schedule::describe_meeting(start)
    );
    match link {
        Some(link) => text.push_str(&format!(": {link}")),
        None => text.push_str(" in the wiki."),
    }
    text
}

/// A name or a line from the chat as Markdown that stays text.
pub fn literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().filter(|c| !c.is_control()) {
        if matches!(
            c,
            '\\' | '*' | '_' | '`' | '~' | '[' | ']' | '<' | '>' | '#' | '|'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A moment as "22 November 2026 at 21:14", local (the section's notice).
fn long_when(at: chrono::DateTime<chrono::Utc>, tz: Tz) -> String {
    at.with_timezone(&tz)
        .format("%-d %B %Y at %H:%M")
        .to_string()
}

/// The link that opens a message in a Matrix client (matrix.to; `via` the sender's server,
/// so a client that does not know the room yet finds it).
pub fn matrix_link(room: &str, event: &str, sender: &str) -> String {
    match sender.split_once(':') {
        Some((_, server)) if !server.is_empty() => {
            format!("https://matrix.to/#/{room}/{event}?via={server}")
        }
        _ => format!("https://matrix.to/#/{room}/{event}"),
    }
}

/// When a message was posted and, a minute or more later, last edited: "on 22 November 2026
/// at 21:14, edited at 21:40".
fn posted(t: &Taken, tz: Tz) -> String {
    let mut text = format!("on {}", long_when(t.posted_at, tz));
    if t.text_at - t.posted_at >= Duration::minutes(1) {
        let same_day = t.text_at.with_timezone(&tz).date_naive()
            == t.posted_at.with_timezone(&tz).date_naive();
        if same_day {
            text.push_str(&format!(
                ", edited at {}",
                t.text_at.with_timezone(&tz).format("%H:%M")
            ));
        } else {
            text.push_str(&format!(", edited on {}", long_when(t.text_at, tz)));
        }
    }
    text
}

/// Whether the minutes' first line says nothing but that they are minutes, of which plenum
/// and when ("Protokoll Hausplenum 22.11.2026"): the page's title says that already.
fn is_bare_title(line: &str, plenum: &str) -> bool {
    if !crate::record::is_title(line) {
        return false;
    }
    let plenum = plenum.to_lowercase();
    const FILLER: [&str; 16] = [
        "plenum",
        "hausplenum",
        "house",
        "vom",
        "von",
        "am",
        "on",
        "of",
        "the",
        "from",
        "des",
        "der",
        "für",
        "for",
        "zum",
        "minutes",
    ];
    line.split(|c: char| c.is_whitespace() || matches!(c, ',' | ':' | '–' | '-' | '·' | '|'))
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        })
        .filter(|w| !w.is_empty())
        .all(|w| {
            crate::record::is_title(&w)
                || w.chars().any(|c| c.is_ascii_digit())
                || month(&w).is_some()
                || FILLER.contains(&w.as_str())
                || plenum.split_whitespace().any(|p| p == w)
                || is_weekday(&w)
        })
}

/// A weekday's name, English or German.
fn is_weekday(w: &str) -> bool {
    const DAYS: [&str; 14] = [
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
        "montag",
        "dienstag",
        "mittwoch",
        "donnerstag",
        "freitag",
        "samstag",
        "sonntag",
    ];
    DAYS.contains(&w) || w.parse::<chrono::Weekday>().is_ok()
}

/// The lines of a message (`own_text`), and which of them go onto the page: not the empty
/// ones, not a first line that only says these are the minutes of the plenum on that day
/// (the page's title says it), not rules, not a page's own marker lines, and not the lines
/// that say who was there, who led and who wrote ([`crate::record::people_lines`]).
fn page_lines<'a>(text: &'a str, plenum: &str) -> (Vec<&'a str>, Vec<usize>) {
    let raw: Vec<&str> = own_text(text).lines().collect();
    let title = (raw.iter())
        .position(|l| !l.trim().is_empty())
        .filter(|&i| is_bare_title(raw[i].trim().trim_start_matches('#').trim(), plenum));
    // A rule is not carried: Outline makes the line above a rule its heading, and a rule has
    // no words the merge could follow. Nor is a marker line of a page's own (minutes pasted
    // from a page): in the section it would end it (`page::is_page_marker`). (A rule or
    // marker inside a code block is the code's.)
    let mut code = false;
    let in_code: Vec<bool> = (raw.iter())
        .map(|l| {
            if code {
                code = !closes_fence(l);
                true
            } else {
                code = opens_fence(l);
                code
            }
        })
        .collect();
    let rule = |i: usize| {
        !in_code[i] && (crate::page::is_rule(raw[i]) || crate::page::is_page_marker(raw[i]))
    };
    // (the page has no attendance and no author: these lines stay in the message alone)
    let people = crate::record::people_lines(&raw, &in_code);
    let kept = (0..raw.len())
        .filter(|&i| Some(i) != title && !raw[i].trim().is_empty() && !rule(i) && !people[i])
        .collect();
    (raw, kept)
}

/// One message's text for the page: its [`page_lines`] as the wiki's Markdown ([`to_wiki`]),
/// a line for each.
fn message_body(text: &str, plenum: &str) -> String {
    let (raw, kept) = page_lines(text, plenum);
    let mut keep = vec![false; raw.len()];
    for &i in &kept {
        keep[i] = true;
    }
    // (the empty lines stay for `to_wiki`: they end a list)
    let lines: Vec<&str> = (0..raw.len())
        .filter(|&i| keep[i] || raw[i].trim().is_empty())
        .map(|i| raw[i])
        .collect();
    // (`page_lines` took the reply fallback off already)
    to_wiki(&lines.join("\n"))
}

/// The messages as they read with the wiki's changes of their section (CHAT-MINUTES.md §5):
/// each message's own text, with the lines people changed in the section in the place of the
/// message's, and the lines they added behind the line they follow there. So a section nobody
/// touched reads exactly as its messages do, empty lines and all, and a change in the wiki
/// changes what is read by just that change. `pairs`: the messages as carried into `section`
/// ([`crate::merge`]). None: the pairs are not of these messages (an edit not carried over yet).
pub fn with_wiki_changes(
    messages: &[&Taken],
    tz: Tz,
    room: &str,
    plenum: &str,
    pairs: &[crate::merge::Pair],
    section: &str,
) -> Option<Vec<String>> {
    let body = section_body(messages, tz, room, plenum);
    let (place, wiki) = crate::merge::held(pairs, &body, section)?;
    // the section's lines in order: (message, its raw line) of the message's lines, the
    // message of the line that opens a message's part (several messages)
    enum From {
        Head(usize),
        Line(usize, usize),
    }
    let mut from = Vec::new();
    let parts: Vec<(Vec<&str>, Vec<usize>)> = (messages.iter())
        .map(|t| page_lines(&t.text, plenum))
        .collect();
    for (m, (_, kept)) in parts.iter().enumerate() {
        if messages.len() > 1 {
            from.push(From::Head(m));
        }
        from.extend(kept.iter().map(|&r| From::Line(m, r)));
    }
    if from.len() != place.len() {
        return None; // (a line the wiki's Markdown has no line for: not told apart)
    }
    // the wiki's own lines, by the line of the messages they follow (None: the first)
    let holder: std::collections::HashMap<usize, usize> = (place.iter().enumerate())
        .filter_map(|(i, at)| Some(((*at)?, i)))
        .collect();
    let mut theirs: std::collections::BTreeMap<Option<usize>, Vec<&str>> = Default::default();
    let mut last = None;
    for (j, line) in wiki.iter().enumerate() {
        match holder.get(&j) {
            Some(i) => last = Some(*i),
            // (Outline's empty paragraph: an empty line)
            None => (theirs.entry(last).or_default()).push(if line == "\\" { "" } else { line }),
        }
    }
    // what comes before raw line `r` of message `m` (`r` past the last: behind them all),
    // which raw lines are gone, and what comes ahead of a message's own lines
    type Lines<'a> = std::collections::BTreeMap<usize, Vec<&'a str>>;
    let mut before: Vec<Lines> = vec![Lines::new(); messages.len()];
    let mut ahead_of: Vec<Vec<&str>> = vec![Vec::new(); messages.len()];
    let mut gone: Vec<std::collections::HashSet<usize>> = vec![Default::default(); messages.len()];
    for (i, at) in place.iter().enumerate() {
        if let (None, From::Line(m, r)) = (at, &from[i]) {
            gone[*m].insert(*r);
        }
    }
    let message_of = |i: usize| match from[i] {
        From::Head(m) | From::Line(m, _) => m,
    };
    for (after, lines) in theirs {
        // where a line of the message stood that the wiki changed, they take its place; else
        // they follow the line they follow in the wiki
        let next = after.map_or(0, |i| i + 1);
        let replaced = match from.get(next) {
            Some(From::Line(m, r))
                if place[next].is_none() && after.is_none_or(|i| message_of(i) == *m) =>
            {
                Some((*m, *r))
            }
            _ => None,
        };
        match (replaced, after.map(|i| &from[i])) {
            (Some((m, r)), _) => before[m].entry(r).or_default().extend(lines),
            (None, Some(From::Line(m, r))) => before[*m].entry(r + 1).or_default().extend(lines),
            (None, Some(From::Head(m))) => ahead_of[*m].extend(lines),
            (None, None) => ahead_of[0].extend(lines),
        }
    }
    let texts = (parts.iter().enumerate()).map(|(m, (raw, kept))| {
        let mut text: Vec<&str> = Vec::new();
        // (lines ahead of the message's own stand behind its title line)
        let first = kept.first().copied().unwrap_or(raw.len());
        for r in 0..=raw.len() {
            if r == first {
                text.extend(&ahead_of[m]);
            }
            text.extend(before[m].get(&r).into_iter().flatten());
            if r < raw.len() && !gone[m].contains(&r) {
                text.push(raw[r]);
            }
        }
        text.join("\n")
    });
    Some(texts.collect())
}

/// The notice that opens the chat minutes' section on the page (CHAT-MINUTES.md §2): when
/// the minutes were posted and last edited (local time) and a link to the message; nobody's
/// name. `ahead`: the section was changed in the wiki since, so the notice does not let the
/// message pass for the current text. The bot finds the section by this notice
/// ([`crate::page::SECTION_MARK`]).
pub fn section_notice(messages: &[&Taken], tz: Tz, room: &str, ahead: bool) -> String {
    let mark = crate::page::SECTION_MARK;
    let mut line = match messages {
        [one] => format!(
            "{mark} {} · [View in Matrix]({})",
            posted(one, tz),
            matrix_link(room, &one.event, &one.sender)
        ),
        several => format!("{mark} · {} messages", several.len()),
    };
    if ahead {
        line.push_str(" · changed here since: this page is the current text");
    }
    format!(":::info\n{line}\n:::")
}

/// What the section says: the messages as they read now ([`message_body`]), each under a
/// line of its own with its time and link when there are several. Every line of it is a line
/// of a message, so an edit changes exactly the lines it changed (`merge`).
pub fn section_body(messages: &[&Taken], tz: Tz, room: &str, plenum: &str) -> String {
    let mut text = String::new();
    for t in messages {
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        if messages.len() > 1 {
            text.push_str(&format!(
                "**Posted {}** · [View in Matrix]({})\n\n",
                posted(t, tz),
                matrix_link(room, &t.event, &t.sender)
            ));
        }
        text.push_str(&message_body(&t.text, plenum));
    }
    text
}

/// Whether a line of a section is the line a message's part starts with when the section has
/// several messages ([`section_body`]).
fn is_part_head(line: &str) -> bool {
    line.starts_with("**Posted ") && line.contains("[View in Matrix](")
}

/// A section without the parts of messages that were withdrawn while other messages keep it.
pub struct Cut {
    /// The section's text without those parts.
    pub body: String,
    /// The pairs without those parts' lines.
    pub pairs: Vec<crate::merge::Pair>,
    /// The lines people had changed or added in those parts (they go under
    /// [`WITHDRAWN_NOTICE`]); empty: nobody had touched them.
    pub moved: String,
    /// The messages (their links, as given) of which lines were moved.
    pub left_of: Vec<String>,
}

/// One of several messages is withdrawn: its part comes out of the section, so that the merge
/// goes on with the messages that are left. A part is what stands from the message's own
/// "Posted …" line to the next message's. In it, a line the bot wrote and nobody changed is
/// dropped (the sender took it back); a line people changed or added is `moved`. `gone`: the
/// Matrix links of the withdrawn messages. None: no part of them is in the section (or the
/// section cannot be laid against the pairs).
pub fn cut_withdrawn(pairs: &[crate::merge::Pair], section: &str, gone: &[String]) -> Option<Cut> {
    use crate::merge::key;
    let heads: Vec<usize> = (0..pairs.len())
        .filter(|&i| is_part_head(&pairs[i].chat))
        .collect();
    let is_gone = |h: usize| {
        gone.iter()
            .any(|link| pairs[h].chat.contains(link.as_str()))
    };
    if !heads.iter().any(|&h| is_gone(h)) {
        return None;
    }
    let chat: Vec<&str> = pairs.iter().map(|p| p.chat.as_str()).collect();
    let (place, wiki) = crate::merge::held(pairs, &chat.join("\n"), section)?;
    // for each line of the section: dropped, moved, or (None) kept
    let mut fate: Vec<Option<bool>> = vec![None; wiki.len()];
    let mut keep = vec![true; pairs.len()];
    let mut left_of = Vec::new();
    for (n, &h) in heads.iter().enumerate() {
        if !is_gone(h) {
            continue;
        }
        let end = heads.get(n + 1).copied().unwrap_or(pairs.len());
        keep[h..end].iter_mut().for_each(|k| *k = false);
        // where the part is on the page: from its first line still there to the next
        // part's (the last part: to the section's end)
        let Some(from) = (h..end).find_map(|i| place[i]) else {
            continue;
        };
        let last = (h..end).rev().find_map(|i| place[i]).unwrap_or(from);
        let to = match heads.get(n + 1) {
            Some(_) => (end..pairs.len())
                .find_map(|i| place[i])
                .unwrap_or(last + 1)
                .max(from),
            None => wiki.len(),
        };
        let mut moved = false;
        for j in from..to {
            // (the bot's line as the wiki gave it back, its own spelling: as for the merge)
            let own = (h..end).any(|i| {
                place[i] == Some(j)
                    && (pairs[i].wiki.as_deref()).is_some_and(|w| key(&wiki[j]) == key(w))
            });
            fate[j] = Some(!own);
            moved |= !own;
        }
        if moved {
            let link = gone.iter().find(|l| pairs[h].chat.contains(l.as_str()));
            left_of.extend(link.cloned());
        }
    }
    let (mut body, mut moved): (Vec<&str>, Vec<&str>) = (Vec::new(), Vec::new());
    let mut j = 0;
    // (an empty line goes where the line before it went)
    let mut last = None;
    for raw in section.lines() {
        if raw.trim().is_empty() {
            match last {
                None => body.push(raw),
                Some(true) => moved.push(raw),
                Some(false) => {}
            }
            continue;
        }
        last = fate.get(j).copied().flatten();
        j += 1;
        match last {
            None => body.push(raw),
            Some(true) => moved.push(raw),
            Some(false) => {}
        }
    }
    let tidy = |lines: Vec<&str>| -> String {
        let mut out: Vec<&str> = Vec::new();
        for l in lines {
            if l.trim().is_empty() && out.last().is_none_or(|p| p.trim().is_empty()) {
                continue;
            }
            out.push(l);
        }
        let mut text = out.join("\n").trim().to_owned();
        // (a code block people changed only a part of stays closed)
        let mut code = false;
        for l in text.lines() {
            code = if code {
                !closes_fence(l)
            } else {
                opens_fence(l)
            };
        }
        if code {
            text.push_str("\n```");
        }
        text
    };
    Some(Cut {
        body: tidy(body),
        pairs: (pairs.iter().zip(&keep))
            .filter(|(_, k)| **k)
            .map(|(p, _)| p.clone())
            .collect(),
        moved: tidy(moved),
        left_of,
    })
}

/// The notice on a section whose messages were withdrawn after people changed it in the wiki:
/// it stays, as the page's own text (no section the bot would find again).
pub const WITHDRAWN_NOTICE: &str = ":::info\nℹ️ These minutes were posted in Matrix and withdrawn there. What was changed or added on this page is kept.\n:::";

/// The words of [`WITHDRAWN_NOTICE`] that find it on a page again.
pub const WITHDRAWN_LINE: &str = "These minutes were posted in Matrix and withdrawn there.";

/// The text of the page the bot makes for minutes of a day without a meeting: the same head
/// as a meeting's page, then the section.
pub fn day_page_text(plenum: &str, day: NaiveDate, section: &str) -> String {
    format!(
        "**{}** · {}\n\n{section}",
        literal(plenum),
        day.format("%A, %-d %B %Y")
    )
}

/// What a thread reply is about.
pub struct Receipt<'a> {
    pub plenum: &'a str,
    /// The meeting ("Sunday, 15 November 2026 at 19:00"), or None: filed by its day.
    pub meeting: Option<String>,
    pub day: NaiveDate,
    /// The copy's link (None in a confidential meeting).
    pub link: Option<String>,
    /// What was read from the message this answers.
    pub read: &'a Read,
    /// The house reads the page (a kitchen's collection).
    pub house_reads: bool,
    pub withdrawn: bool,
    /// A day written in the message that was not used ([`unused_day`]).
    pub unused_day: Option<String>,
    /// How many messages are filed with this one (itself too).
    pub messages: usize,
    /// The section was changed in the wiki since: the page is the current text.
    pub ahead: bool,
    /// The message's last change is not on the page yet (the wiki did not take it).
    pub unwritten: bool,
    /// Withdrawn, and the section stayed on the page: people had changed it there.
    pub left: bool,
    /// The section is the page's own text now (dissolved there): the message is followed no
    /// more.
    pub released: bool,
    /// The page is archived or deleted in the wiki: nothing reaches it until it is back.
    pub away: bool,
}

/// Lines a reply about changes not carried over quotes at most (a room message has a size
/// limit; a reply that is refused would be tried again at every tick).
const NOT_CARRIED_SHOWN: usize = 40;

/// The thread reply when changes of a message were not carried into the wiki, because the
/// lines they change were changed there (CHAT-MINUTES.md §2): the lines, so nothing is lost
/// without a word.
pub fn not_carried(skipped: &[String], link: Option<&str>) -> String {
    let all: Vec<&str> = (skipped.iter())
        .flat_map(|s| s.lines())
        .filter(|l| !l.trim().is_empty())
        .collect();
    let mut lines: Vec<String> = (all.iter().take(NOT_CARRIED_SHOWN))
        .map(|l| format!("> {}", literal(l.trim())))
        .collect();
    if all.len() > NOT_CARRIED_SHOWN {
        lines.push(format!(
            "(and {} more lines: compare your message with the page)",
            all.len() - NOT_CARRIED_SHOWN
        ));
    }
    let page = match link {
        Some(l) => format!("the wiki page ({l})"),
        None => "the wiki page".to_owned(),
    };
    format!(
        "⚠️ Not carried into the wiki: these lines of the edit replace lines that were changed \
         there, and what people wrote in the wiki is never overwritten. If they belong on \
         {page}, please put them in there by hand:\n\n{}",
        lines.join("\n")
    )
}

/// The thread reply to a message filed as minutes (CHAT-MINUTES.md §6). It repeats only what the
/// message says, never anything from the wiki.
pub fn receipt(r: &Receipt) -> String {
    let what = match &r.meeting {
        Some(m) => format!("the minutes of {}, {m}", r.plenum),
        None => format!(
            "minutes of {} by their day, {} (no meeting in the calendar)",
            r.plenum,
            r.day.format("%A %-d %B %Y")
        ),
    };
    if r.withdrawn {
        let mut text =
            format!("↩️ Withdrawn: no longer {what}. Its decisions and tasks are taken out again.");
        if r.left {
            text.push_str(
                " The lines people changed or added on the wiki page are kept there; the rest \
                 of the message is off the page.",
            );
        }
        return text;
    }
    let mut text = format!("📥 Filed as {what}");
    match &r.link {
        Some(link) => text.push_str(&format!(": {link}")),
        None => text.push('.'),
    }
    if r.house_reads {
        text.push_str(" (the whole house can read it in the wiki)");
    }
    let lines = |label: &str, items: &[String]| {
        (!items.is_empty()).then(|| {
            format!(
                "{label} ({}): {}",
                items.len(),
                items
                    .iter()
                    .map(|i| literal(i))
                    .collect::<Vec<_>>()
                    .join("; ")
            )
        })
    };
    let read: Vec<String> = [
        lines("Decisions", &r.read.decisions),
        lines("Tasks", &r.read.tasks),
        lines("Postponed", &r.read.postponed),
        lines("Done", &r.read.done),
    ]
    .into_iter()
    .flatten()
    .collect();
    if read.is_empty() {
        text.push_str(
            "\n\nNo decisions or tasks recognised. Lines that start with Decision:, Task: or \
             Postponed: (also Beschluss:, Aufgabe:, Vertagt:) are tracked.",
        );
    } else {
        for line in read {
            text.push_str("\n\n");
            text.push_str(&line);
        }
    }
    if let Some(day) = &r.unused_day {
        text.push_str(&format!(
            "\n\nThe day in the message ({}) was not used. Meant another meeting? Answer with \
             `!minutes <day>`.",
            literal(day)
        ));
    }
    if r.released {
        text.push_str(
            "\n\n✏️ The minutes are no section of the wiki page any more (the section was \
             dissolved there): the page is the minutes now, and edits of your message no \
             longer reach it.",
        );
        return text;
    }
    if r.away {
        text.push_str(
            "\n\n⚠️ The wiki page of these minutes is archived or deleted, so edits of your \
             message do not reach it. When the page is restored within 30 days, I carry them in.",
        );
    }
    if r.ahead {
        text.push_str(
            "\n\n✏️ Changed in the wiki since: the page is the current text. Edits of your \
             message still go in, except into lines changed there.",
        );
    }
    if r.unwritten {
        text.push_str(
            "\n\n⚠️ The last edit is not on the wiki page yet: the wiki did not take it. I keep \
             trying.",
        );
    }
    text.push_str(
        "\n\nEdit your message and I follow. Not the minutes? Answer with `!minutes undo`.",
    );
    if r.messages > 1 {
        text.push_str(&format!(
            "\n\nThis meeting has {} minutes messages; all of them are on the page. To replace \
             an earlier one, delete it or answer it with `!minutes undo`.",
            r.messages
        ));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
Protokoll Hausplenum 15.11.
Anwesend: Anna, Ben, Cara

Fahrradkeller: zu voll, jedes Rad bekommt ein Namensschild.
Beschluss: Räder ohne Schild kommen im Januar in die Werkstatt.
Aufgabe: Anna besorgt Schilder bis 30.11.
Vertagt: Werkzeugregal";

    const PLAIN: &str = "\
Minutes of the house plenum
We talked about the garden and the bikes.
The garden party is in June, Ben asks the neighbours.
Nobody wanted to talk about the cellar.";

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 27).unwrap()
    }

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn the_sample_and_a_plain_message_are_minutes() {
        assert!(is_minutes(SAMPLE));
        assert!(is_minutes(PLAIN));
        let r = read(SAMPLE);
        assert_eq!(
            r.decisions,
            ["Räder ohne Schild kommen im Januar in die Werkstatt."]
        );
        assert_eq!(r.tasks, ["Anna besorgt Schilder bis 30.11."]);
        assert_eq!(r.postponed, ["Werkzeugregal"]);
        assert!(r.done.is_empty());
        assert_eq!(read(PLAIN), Read::default());
    }

    #[test]
    fn what_is_not_minutes() {
        for body in [
            "Protokoll kommt morgen",
            "Protokoll kommt morgen\nversprochen",
            "Protokollant gesucht\na\nb\nc",
            &format!(
                "Gestern im Plenum hat Anna das Protokoll geschrieben.\n{}",
                "a\n".repeat(5)
            ),
            &format!("Protokoll {}\na\nb\nc", "x".repeat(80)),
            "",
        ] {
            assert!(!is_minutes(body), "{body}");
        }
        for body in [
            "## 📝 **Plenumsprotokoll** 15.11.\na\nb\nc",
            "MINUTES house plenum\na\nb\nc",
            "Protocol: kitchen\na\nb\nc",
            &format!("Protokoll\n{}", "Ein langer Absatz. ".repeat(20)),
            "> <@ben:example.org> where are the minutes?\n\nProtokoll\na\nb\nc",
        ] {
            assert!(is_minutes(body), "{body}");
        }
    }

    #[test]
    fn a_question_is_no_minutes_and_short_minutes_with_an_entry_are() {
        for body in [
            "Protokoll schreibt heute wer?\nIch nicht\nIch auch nicht\nDann Anna",
            "Protokoll kommt morgen",
            "Protokoll kommt morgen\nversprochen",
            "Protokoll 28.11.",
        ] {
            assert!(!is_minutes(body), "{body}");
        }
        for body in [
            "Protokoll 28.11.\nBeschluss: Gelbe Tonnen\nAufgabe: Ben bestellt",
            "Protokoll\nVertagt: Werkzeugregal",
            "Plenumprotokoll 28.11.\nBeschluss: Gelbe Tonnen",
            "Kurzprotokoll\nAufgabe: Ben bestellt",
            "Ergebnisprotokoll vom Plenum\n- [ ] Ben bestellt",
        ] {
            assert!(is_minutes(body), "{body}");
        }
    }

    /// The labels this reader knew before `record` (every one of them is still read, in
    /// every form), but for those the owner took out on 2026-12-03 because they are said of
    /// other things as often ([`TAKEN_OUT`]).
    const OLD_LABELS: [(&str, &[&str]); 4] = [
        (
            "decision",
            &[
                "decision",
                "decisions",
                "decided",
                "resolution",
                "agreed",
                "agreement",
                "consensus",
                "beschluss",
                "beschlüsse",
                "beschluesse",
                "beschlossen",
                "entscheidung",
                "entscheidungen",
                "entschieden",
                "einigung",
                "konsens",
            ],
        ),
        (
            "task",
            &[
                "task",
                "tasks",
                "to do",
                "to-do",
                "todo",
                "todos",
                "to-dos",
                "to dos",
                "todo's",
                "action",
                "actions",
                "action item",
                "action items",
                "aufgabe",
                "aufgaben",
                "zu tun",
                "zu erledigen",
            ],
        ),
        (
            "postponed",
            &[
                "postponed",
                "deferred",
                "adjourned",
                "tabled",
                "carried over",
                "not reached",
                "vertagt",
                "verschoben",
                "nicht geschafft",
            ],
        ),
        (
            "done",
            &[
                "done",
                "completed",
                "finished",
                "erledigt",
                "fertig",
                "abgeschlossen",
            ],
        ),
    ];

    /// Labels of before that are read for nothing now: "Resolved: the heating works again"
    /// is no decision, "Auftrag: Hausverwaltung hat den Keller geräumt" no task, "Nächstes
    /// Mal: bitte Tassen mitbringen" postpones nothing.
    const TAKEN_OUT: [&str; 7] = [
        "resolved",
        "auftrag",
        "aufträge",
        "auftraege",
        "next time",
        "nächstes mal",
        "offen geblieben",
    ];

    #[test]
    fn the_labels_taken_out_are_read_for_nothing() {
        for label in TAKEN_OUT {
            for line in [
                format!("{label}: the thing"),
                format!("- {label}: the thing"),
                format!("**{label}:** the thing"),
                format!("{}: the thing", label.to_uppercase()),
                format!("{label}:\n- the thing"),
                format!("## Keller\n{label}: the thing"),
            ] {
                assert_eq!(read(&line), Read::default(), "{line:?}");
            }
        }
    }

    #[test]
    fn every_label_is_read_in_both_forms() {
        for (kind, labels) in OLD_LABELS {
            for label in labels {
                let cap: String = label
                    .chars()
                    .enumerate()
                    .map(|(i, c)| {
                        if i == 0 {
                            c.to_uppercase().next().unwrap()
                        } else {
                            c
                        }
                    })
                    .collect();
                for line in [
                    format!("{cap}: the thing"),
                    format!("- {cap}: the thing"),
                    format!("**{cap}:** the thing"),
                    format!("**{cap}**: the thing"),
                    format!("{}: the thing", label.to_uppercase()),
                    format!("✅ {cap}: the thing"),
                    format!("{cap}:\n- the thing"),
                    format!("## {cap}\n- the thing"),
                    format!("**{cap}**\nthe thing"),
                    format!("{cap}:\nthe thing"),
                ] {
                    let r = read(&line);
                    let got = match kind {
                        "decision" => &r.decisions,
                        "task" => &r.tasks,
                        "postponed" => &r.postponed,
                        _ => &r.done,
                    };
                    assert_eq!(got, &strings(&["the thing"]), "{line:?}: {r:?}");
                }
            }
        }
    }

    #[test]
    fn a_section_ends_at_an_empty_line_a_label_or_a_heading() {
        let r = read("Beschlüsse:\n- a\n- b\n\n- c\nAufgaben:\n- d\n## Garten\n- e");
        assert_eq!(r.decisions, ["a", "b"]);
        assert_eq!(r.tasks, ["d"]);
        let r = read("## Decisions\n1. one\n2. two\nTasks:\n* three");
        assert_eq!(r.decisions, ["one", "two"]);
        assert_eq!(r.tasks, ["three"]);
    }

    #[test]
    fn sections_end_where_the_minutes_go_on_and_none_is_no_entry() {
        let r = |d: &[&str], t: &[&str], p: &[&str], done: &[&str]| Read {
            decisions: strings(d),
            tasks: strings(t),
            postponed: strings(p),
            done: strings(done),
        };
        let unfilled = crate::protocol::DEFAULT_CHAT_TEMPLATE
            .replace("{{plenum}}", "House plenum")
            .replace("{{date}}", "15 November 2026")
            .replace("{{n}}", "1")
            .replace("{{topic}}", "Bins")
            .replace("{{open_tasks}}", "- [ ] Ben: write to the landlord");
        assert!(unfilled.contains("## 1. Bins\n\n**Background**\n\n**Outcome**\n"));
        let cases = [
            (
                "Protokoll 15.11.\nBeschlüsse:\n- Räder ohne Schild kommen in die Werkstatt\nSonstiges:\n- Sommerfest im Juni\nTOP 2 Garten\nBen fragt die Nachbarn.",
                r(&["Räder ohne Schild kommen in die Werkstatt"], &[], &[], &[]),
            ),
            (
                "## Beschlüsse\n\n- Gelbe Tonnen\n- Ein neuer Plan",
                r(&["Gelbe Tonnen", "Ein neuer Plan"], &[], &[], &[]),
            ),
            ("Beschluss:\n\nAufgabe:", Read::default()),
            (
                "Decisions: none\nAufgaben: keine\nVertagt:\n- nichts",
                Read::default(),
            ),
            (
                "Beschlüsse: Keine.\nTasks:\n- n/a\nDone: nein\nPostponed:\n• /\nAufträge: entfällt",
                Read::default(),
            ),
            ("Nächstes Plenum: 29.11., 19 Uhr", Read::default()),
            ("Verschoben: auf den 29.11.", Read::default()),
            ("Vertagt:\n- 19:00\n- 13.12. um 19 Uhr", Read::default()),
            ("Vertagt: Werkzeugregal", r(&[], &[], &["Werkzeugregal"], &[])),
            ("To-Dos:\n- Anna bestellt", r(&[], &["Anna bestellt"], &[], &[])),
            (
                "Aufgaben (bis nächstes Mal):\n- Anna bestellt",
                r(&[], &["Anna bestellt"], &[], &[]),
            ),
            (
                "Beschluesse:\n•Gelbe Tonnen\n– Ein Plan\n-Kein Grill",
                r(&["Gelbe Tonnen", "Ein Plan", "Kein Grill"], &[], &[], &[]),
            ),
            (
                "Aufgaben:\nAnna bestellt\nBen fragt\n\nSpäter mehr",
                r(&[], &["Anna bestellt", "Ben fragt"], &[], &[]),
            ),
            (unfilled.as_str(), Read::default()),
        ];
        let wrong: Vec<String> = (cases.iter())
            .filter(|(body, want)| read(body) != *want)
            .map(|(body, _)| format!("{body:?}: {:?}", read(body)))
            .collect();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn what_is_no_entry() {
        let r = read("Ergebnis: alles gut\nResult: fine\nWir haben Beschluss: keiner\nDecisions:\n-\n\nTasks:\n- \n\nPostponed:\n–\nDone:\n- [ ] Ben: write to the landlord (since 1 Nov 2026)");
        assert_eq!(r, Read::default(), "{r:?}");
        let r = read("Beschluss:\n\nAufgabe:");
        assert_eq!(r, Read::default());
        let r = read("```\nBeschluss: in code\n```\nTask: real");
        assert!(r.decisions.is_empty());
        assert_eq!(r.tasks, ["real"]);
    }

    #[test]
    fn checkboxes_are_tasks_and_done() {
        let r = read("- [ ] Anna: Schilder\n- [x] Ben: Tonne kaufen\nDone:\n- [x] Cara: Liste\n- [ ] Dirk: offen");
        assert_eq!(r.tasks, ["Anna: Schilder"]);
        assert_eq!(r.done, ["Ben: Tonne kaufen", "Cara: Liste"]);
        let r = read("Erledigt: Ben: Tonne kaufen");
        assert_eq!(r.done, ["Ben: Tonne kaufen"]);
    }

    #[test]
    fn a_day_in_the_first_two_lines() {
        let d = |body: &str| day_in(body, today());
        assert_eq!(d("Protokoll 15.11."), Some(day(2026, 11, 15)));
        assert_eq!(d("Protokoll 15.11"), Some(day(2026, 11, 15)));
        assert_eq!(d("Protokoll vom 15.11.2026"), Some(day(2026, 11, 15)));
        assert_eq!(d("Protokoll (2026-11-15)"), Some(day(2026, 11, 15)));
        assert_eq!(
            d("Protokoll\nPlenum am 15. November"),
            Some(day(2026, 11, 15))
        );
        assert_eq!(d("Minutes 15 Nov 2026"), Some(day(2026, 11, 15)));
        assert_eq!(d("Minutes, 3. März:"), None, "more than 60 days back");
        assert_eq!(d("Protokoll\nzweite Zeile\n15.11."), None, "only two lines");
        assert_eq!(d("Protokoll 30.11."), None, "in the future");
        assert_eq!(d("Protokoll 15.12.2026"), None, "in the future");
        assert_eq!(d("Protokoll um 19.00 Uhr"), None);
        assert_eq!(d("Protokoll"), None);
        // early in January a day of December is last year's
        let jan = day(2027, 1, 3);
        assert_eq!(day_in("Protokoll 29.12.", jan), Some(day(2026, 12, 29)));
    }

    #[test]
    fn a_day_that_was_not_used() {
        let nov15 = day(2026, 11, 15);
        let u = |body: &str, filed| unused_day(body, today(), filed);
        assert_eq!(
            u("Protokoll Plenum 3.9.\nx", nov15).as_deref(),
            Some("3.9.")
        );
        assert_eq!(u("Protokoll 30.11.", nov15).as_deref(), Some("30.11."));
        assert_eq!(
            u("Minutes\n3. September", nov15).as_deref(),
            Some("3. September")
        );
        assert_eq!(u("Protokoll 15.11.", nov15), None, "used");
        assert_eq!(u("Protokoll", nov15), None, "none written");
        assert_eq!(u("Protokoll 3.9.", day(2026, 9, 3)), None, "moved there");
    }

    #[test]
    fn the_nudge_names_both_words() {
        let start: MeetingKey = "2026-11-15 19:00".parse().unwrap();
        let text = nudge("House plenum", start, None);
        assert!(
            text.contains("starts with \"Protokoll\" or \"Minutes\""),
            "{text}"
        );
    }

    #[test]
    fn the_meeting_minutes_belong_to() {
        let m = |id: &str, s: &str| (id.to_owned(), s.parse::<MeetingKey>().unwrap());
        let meetings = vec![
            m("nov1", "2026-11-01 19:00"),
            m("nov15a", "2026-11-15 10:00"),
            m("nov15b", "2026-11-15 19:00"),
            m("dec6", "2026-12-06 19:00"),
        ];
        let now = |s: &str| s.parse::<MeetingKey>().unwrap().0;
        let pick = |d, n| meeting_for(d, &meetings, now(n));
        // by the day; two that day: the latest that started, else the first
        assert_eq!(
            pick(Some(day(2026, 11, 1)), "2026-11-16 10:00").as_deref(),
            Some("nov1")
        );
        assert_eq!(
            pick(Some(day(2026, 11, 15)), "2026-11-16 10:00").as_deref(),
            Some("nov15b")
        );
        assert_eq!(
            pick(Some(day(2026, 11, 15)), "2026-11-15 12:00").as_deref(),
            Some("nov15a")
        );
        assert_eq!(pick(Some(day(2026, 11, 14)), "2026-11-16 10:00"), None);
        // without a day: the latest that started, at most 21 days back
        assert_eq!(pick(None, "2026-11-16 10:00").as_deref(), Some("nov15b"));
        assert_eq!(pick(None, "2026-12-06 18:00").as_deref(), Some("nov15b"));
        assert_eq!(pick(None, "2026-12-07 10:00").as_deref(), Some("dec6"));
        assert_eq!(pick(None, "2026-12-27 18:00").as_deref(), Some("dec6"));
        assert_eq!(
            pick(None, "2026-12-28 20:00"),
            None,
            "no meeting in 21 days"
        );
        assert_eq!(pick(None, "2026-10-30 20:00"), None);
    }

    #[test]
    fn the_wiki_copy_keeps_the_lines_and_nothing_breaks_the_page() {
        assert_eq!(to_wiki("Protokoll\nAnna\nBen"), "Protokoll\n\nAnna\n\nBen");
        assert_eq!(
            to_wiki("Aufgaben:\n- a\n- [ ] b\n  - c\n\nEnde"),
            "Aufgaben:\n\n- a\n- [ ] b\n  - c\n\nEnde"
        );
        assert_eq!(
            to_wiki("Code:\n```\nx\n\ny\n```\nnach"),
            "Code:\n\n```\nx\n\ny\n```\n\nnach"
        );
        assert_eq!(
            to_wiki(":::warning\nboo\n:::"),
            "\\:::warning\n\nboo\n\n\\:::"
        );
        assert_eq!(
            to_wiki("Bild ![Plan](https://example.org/p.png) und ![x](mxc://example.org/abc)"),
            "Bild [Plan](https://example.org/p.png) und x"
        );
        assert_eq!(
            to_wiki("@[Anna](mention://1/user/2) und [klick](javascript:alert) [web](https://example.org) [mail](mailto:a@example.org)"),
            "@Anna und klick [web](https://example.org) [mail](mailto:a@example.org)"
        );
        // a reply's fallback is not on the page, a quote of the minutes' own is
        assert_eq!(
            message_body("> <@ben:example.org> wo?\n\nProtokoll\nx", "House plenum"),
            "x"
        );
        assert_eq!(
            message_body("Protokoll\n> sagt Ben\n\nx", "House plenum"),
            "> sagt Ben\n\nx"
        );
        assert_eq!(
            to_wiki("| a | b |\n|---|---|\n| 1 | 2 |"),
            "| a | b |\n|---|---|\n| 1 | 2 |"
        );
    }

    #[test]
    fn an_inline_fence_or_a_link_title_breaks_nothing() {
        assert_eq!(
            to_wiki("```x```\n:::tip\nboo\n:::"),
            "```x```\n\n\\:::tip\n\nboo\n\n\\:::"
        );
        assert_eq!(
            to_wiki("```\ncode ```x``` still\n```\n:::tip"),
            "```\ncode ```x``` still\n```\n\n\\:::tip"
        );
        assert_eq!(
            to_wiki(
                r#"[t](javascript:alert "x") [w](https://example.org "x") [u](< javascript:x>)"#
            ),
            r#"t [w](https://example.org "x") u"#
        );
        let r = read("```x```\nBeschluss: gilt\n```\nAufgabe: im Code\n```");
        assert_eq!(r.decisions, ["gilt"], "{r:?}");
        assert!(r.tasks.is_empty(), "{r:?}");
    }

    #[test]
    fn a_command_line_before_the_minutes_goes() {
        assert_eq!(
            without_command("!minutes\nProtokoll\nx", &[]),
            "Protokoll\nx"
        );
        assert_eq!(
            without_command("!minutes kitchen\nProtokoll", &["kitchen"]),
            "Protokoll"
        );
        assert_eq!(without_command("!minutes done\nx", &[]), "!minutes done\nx");
        assert_eq!(without_command("Protokoll\nx", &[]), "Protokoll\nx");
    }

    #[test]
    fn a_plenum_named_in_the_first_line() {
        assert!(names_plenum(
            "Protokoll kitchen-1 15.11.\nx",
            "kitchen-1",
            "Kitchen one"
        ));
        assert!(names_plenum(
            "Protokoll Kitchen One\nx",
            "kitchen-1",
            "Kitchen one"
        ));
        assert!(!names_plenum(
            "Protokoll\nkitchen-1",
            "kitchen-1",
            "Kitchen one"
        ));
    }

    #[test]
    fn done_lines_and_postponed_topics_match_loosely() {
        assert!(same(
            "Ben: Tonne kaufen",
            "Ben: Tonne kaufen (since 1 Nov 2026)"
        ));
        assert!(same("tonne kaufen", "Ben: **Tonne** kaufen"));
        assert!(same("Werkzeugregal", "Werkzeugregal im Keller"));
        assert!(!same("Regal", "Werkzeugregal"));
        assert!(!same("ab", "ab cd"));
    }

    #[test]
    fn a_done_line_closes_the_task_it_names_and_no_other() {
        let task = "Anna: order the name tags (since 1 Nov 2026)";
        // the template's ticked checkbox, with and without the day
        assert!(closes("Anna: order the name tags (since 1 Nov 2026)", task));
        assert!(closes("anna order the name tags", task));
        // a part of it that is long enough, either way round
        assert!(closes("order the name tags", task));
        assert!(closes(
            "Anna: order the name tags for the bike cellar",
            task
        ));
        // a name or a word alone would close every task that has it
        assert!(!closes("Anna", task));
        assert!(!closes("name tags", task));
        assert!(!closes("Ben: order the name tags", task));
        assert!(!closes("", task));
    }

    fn taken(name: &str, posted: &str, changed: &str, text: &str) -> Taken {
        Taken {
            event: "$e".into(),
            thread: "$e".into(),
            sender: "@anna:example.org".into(),
            sender_name: name.into(),
            taken_by: None,
            posted_at: posted.parse().unwrap(),
            text: text.into(),
            text_at: changed.parse().unwrap(),
            withdrawn: None,
            reaction: Default::default(),
            reaction_event: None,
            receipt: Default::default(),
            receipt_message: None,
        }
    }

    #[test]
    fn the_section_says_when_the_minutes_were_posted_and_links_them() {
        let tz: Tz = "Europe/Berlin".parse().unwrap();
        let room = "!house:example.org";
        let a = taken(
            "Anna",
            "2026-11-16T09:12:00Z",
            "2026-11-16T09:40:00Z",
            SAMPLE,
        );
        let notice = section_notice(&[&a], tz, room, false);
        assert_eq!(
            notice,
            ":::info\n📥 Posted in Matrix on 16 November 2026 at 10:12, edited at 10:40 · [View in Matrix](https://matrix.to/#/!house:example.org/$e?via=example.org)\n:::"
        );
        // changed in the wiki since: the notice does not let the message pass for current
        assert!(section_notice(&[&a], tz, room, true).contains("changed here since"));
        // the title line goes (the page's title says it) and so does who was there (a page
        // has no attendance); every other line is there
        let body = section_body(&[&a], tz, room, "House plenum");
        assert!(!body.contains("Protokoll Hausplenum 15.11."), "{body}");
        assert!(
            !body.contains("Anwesend") && !body.contains("Cara"),
            "{body}"
        );
        assert!(
            body.starts_with("Fahrradkeller: zu voll, jedes Rad bekommt ein Namensschild.\n\n"),
            "{body}"
        );
        // the section is found again in the page, and its body in it
        let text = crate::page::section(&notice, &body);
        let page = format!("**House plenum** · …\n\n{text}\n\n## Topics\n\n### Bins");
        let s = crate::page::chat_section(&page).unwrap();
        assert_eq!(&page[s.range.clone()], text);
        assert_eq!(&page[s.body.clone()], body);
        let b = taken(
            "Ben_x",
            "2026-11-17T09:00:00Z",
            "2026-11-17T09:00:00Z",
            "Teil 2\n---\nmehr",
        );
        assert!(section_notice(&[&a, &b], tz, room, false).contains("2 messages"));
        let body = section_body(&[&a, &b], tz, room, "House plenum");
        assert!(body.contains("**Posted on 17 November 2026 at 10:00** · [View in Matrix]"));
        // a rule in a message is not carried (`page_lines`)
        assert!(body.contains("Teil 2\n\nmehr"), "{body}");
        let text = crate::page::section(&section_notice(&[&a, &b], tz, room, false), &body);
        let s = crate::page::chat_section(&text).unwrap();
        assert_eq!(s.range, 0..text.len());
    }

    /// A message of minutes with this text, and its section as the bot wrote it.
    fn written(text: &str) -> (Taken, String, Vec<crate::merge::Pair>) {
        let tz: Tz = "Europe/Berlin".parse().unwrap();
        let t = taken("Anna", "2026-11-16T09:12:00Z", "2026-11-16T09:12:00Z", text);
        let body = section_body(&[&t], tz, "!house:example.org", "House plenum");
        let pairs = crate::merge::merge(&[], &body, "").pairs(&body);
        (t, body, pairs)
    }

    fn with_changes(t: &Taken, pairs: &[crate::merge::Pair], section: &str) -> String {
        let tz: Tz = "Europe/Berlin".parse().unwrap();
        with_wiki_changes(
            &[t],
            tz,
            "!house:example.org",
            "House plenum",
            pairs,
            section,
        )
        .expect("the pairs are of this message")
        .remove(0)
    }

    #[test]
    fn a_section_nobody_touched_reads_exactly_as_its_message() {
        const LINES: &[&str] = &[
            "## Bins",
            "### Garden party",
            "1. Projector",
            "**Keller AG**",
            "Fahrradkeller: zu voll, jedes Rad bekommt ein Schild.",
            "✅ Yellow bins from May",
            "❌ A live band",
            "🤝 A party on 20 June, until 22:00",
            "⏳ The tool shelf",
            "➡️ Ben: order the bins by 1 May",
            "❓ Who keeps the budget?",
            "Beschluss: Räder ohne Schild kommen in die Werkstatt.",
            "Aufgabe: Anna besorgt Schilder bis 30.11.",
            "Vertagt: Werkzeugregal",
            "Tasks:",
            "Decisions:",
            "Done:",
            "Next plenum:",
            "- a point",
            "  - a deeper point",
            "- [ ] Dana: the keys",
            "- [x] Emil: the lamp",
            "We talked for a long time and found nothing.",
            "Minutes House plenum 22.11.2026",
            "---",
            "```\ncode: ✅ not read\n\n- [ ] nor this\n```",
            "-",
        ];
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for round in 0..3000 {
            let n = 1 + next(14);
            let mut text = String::new();
            for i in 0..n {
                if i > 0 {
                    text.push_str(["\n", "\n", "\n\n"][next(3)]);
                }
                text.push_str(LINES[next(LINES.len())]);
            }
            let (t, body, pairs) = written(&text);
            // untouched (also as Outline writes it anew): the message itself, so what is
            // read for the lists is the same whichever side it is read from
            let outline = body.replace("\n- ", "\n* ").replace('(', "\\(");
            for section in [&body, &outline] {
                assert_eq!(with_changes(&t, &pairs, section), text, "round {round}");
            }
            // a person changes the section's first line and adds one at its end: both are
            // read, the first in the place of the message's line, and every other line of the
            // message stands as it stood
            let (raw, kept) = page_lines(&text, "House plenum");
            let Some(&changed) = kept.first() else {
                continue; // (nothing of it is on the page)
            };
            let mut lines: Vec<&str> = body.lines().collect();
            lines[0] = "✅ Changed by a person";
            lines.extend(["", "➡️ Added by a person"]);
            let now = with_changes(&t, &pairs, &lines.join("\n"));
            let theirs = |l: &&str| l.ends_with("by a person");
            let got: Vec<&str> = now.lines().filter(theirs).collect();
            assert_eq!(
                got,
                ["✅ Changed by a person", "➡️ Added by a person"],
                "round {round}: {now}"
            );
            let rest: Vec<&str> = now.lines().filter(|l| !theirs(l)).collect();
            let mut want = raw.clone();
            want.remove(changed);
            assert_eq!(rest, want, "round {round}");
            let at = now
                .lines()
                .position(|l| l == "✅ Changed by a person")
                .unwrap();
            assert_eq!(
                at, changed,
                "round {round}: in the place of the message's line"
            );
        }
    }

    #[test]
    fn a_change_in_the_wiki_changes_what_is_read_by_just_that_change() {
        let text = "Minutes House plenum 15.11.\n\n## Bins\nToo many bins.\n✅ Yellow ones\n➡️ Ben: order them\n\n## Garden\n⏳ The party\n\nNext plenum:\n- the cellar";
        let (t, body, pairs) = written(text);
        let before = read(text);
        assert_eq!(before.decisions, ["Bins: Yellow ones"]);
        // changed in the wiki: the decision's colour, a task added under the garden, the
        // cellar taken out
        let section = body
            .replace("✅ Yellow ones", "✅ Blue ones")
            .replace(
                "⏳ The party",
                "⏳ The party\n\n➡️ Cara: ask the neighbours",
            )
            .replace("\n- the cellar", "");
        let now = with_changes(&t, &pairs, &section);
        assert_eq!(
            now,
            "Minutes House plenum 15.11.\n\n## Bins\nToo many bins.\n✅ Blue ones\n➡️ Ben: order them\n\n## Garden\n⏳ The party\n➡️ Cara: ask the neighbours\n\nNext plenum:"
        );
        let r = read(&now);
        assert_eq!(r.decisions, ["Bins: Blue ones"]);
        assert_eq!(r.tasks, ["Ben: order them", "Cara: ask the neighbours"]);
        assert_eq!(r.postponed, before.postponed[..1]);
        // a code block left open is closed on the page (the rest of the page would be code):
        // a line the message has not, so the section is read by itself
        let (t, body, pairs) = written("Minutes\n```\nopen");
        let tz: Tz = "Europe/Berlin".parse().unwrap();
        assert!(with_wiki_changes(
            &[&t],
            tz,
            "!house:example.org",
            "House plenum",
            &pairs,
            &body
        )
        .is_none());
        // an edit of the message not carried over yet: not laid against it
        let edited = taken(
            "Anna",
            "2026-11-16T09:12:00Z",
            "2026-11-16T09:30:00Z",
            "Minutes\nother",
        );
        assert!(with_wiki_changes(
            &[&edited],
            tz,
            "!house:example.org",
            "House plenum",
            &pairs,
            &section
        )
        .is_none());
    }

    #[test]
    fn only_a_bare_title_line_goes() {
        for t in [
            "Protokoll Hausplenum 22.11.2026",
            "Minutes House plenum, Sunday 22 November",
            "Plenumsprotokoll vom 22.11.",
        ] {
            assert!(is_bare_title(t, "House plenum"), "{t}");
        }
        for t in [
            "Protokoll 22.11. – Moderation Anna",
            "Protokoll: wir haben über den Beamer geredet",
            "Hausplenum 22.11.",
        ] {
            assert!(!is_bare_title(t, "House plenum"), "{t}");
        }
    }

    #[test]
    fn what_the_reply_quotes_from_the_minutes_stays_text() {
        let odd = "Protokoll Hausplenum\nBeschluss: **alle** zahlen [hier](https://evil.example) @room\nAufgabe: _Eve_ @eve:example.org räumt auf";
        let r = read(odd);
        let text = receipt(&Receipt {
            plenum: "House plenum",
            meeting: None,
            day: day(2026, 11, 15),
            link: None,
            read: &r,
            house_reads: false,
            withdrawn: false,
            unused_day: Some("**1.12.**".into()),
            messages: 1,
            ahead: false,
            unwritten: false,
            left: false,
            released: false,
            away: false,
        });
        let json = mxbot_common::format::Message::markdown(
            mxbot_common::format::Text::new().trusted_markup(text.clone()),
        )
        .to_json(None);
        let html = json["formatted_body"].as_str().unwrap();
        // as read (the reader keeps a link's text and drops emphasis), shown as it is
        for quoted in [
            "alle zahlen hier @room",
            "Eve @eve:example.org räumt auf",
            "(**1.12.**)",
        ] {
            assert!(html.contains(quoted), "{quoted} in {html}");
        }
        assert!(
            !html.contains("<a ") && !html.contains("<strong>") && !html.contains("<em>"),
            "{html}"
        );
        assert_eq!(json["m.mentions"], serde_json::json!({}));
    }

    #[test]
    fn the_reply_says_what_was_read_and_nothing_else() {
        let r = read(SAMPLE);
        let base = Receipt {
            plenum: "House plenum",
            meeting: Some("Sunday, 15 November 2026 at 19:00".into()),
            day: day(2026, 11, 15),
            link: Some("https://wiki.example.org/doc/x".into()),
            read: &r,
            house_reads: false,
            withdrawn: false,
            unused_day: None,
            messages: 1,
            ahead: false,
            unwritten: false,
            left: false,
            released: false,
            away: false,
        };
        let text = receipt(&base);
        assert!(text.starts_with("📥 Filed as the minutes of House plenum, Sunday, 15 November 2026 at 19:00: https://wiki.example.org/doc/x"), "{text}");
        assert!(text.contains("Decisions (1): Räder ohne Schild"));
        assert!(text.contains("Tasks (1): Anna besorgt"));
        assert!(text.contains("Postponed (1): Werkzeugregal"));
        assert!(text.ends_with("`!minutes undo`."));
        let none = Read::default();
        let text = receipt(&Receipt {
            link: None,
            read: &none,
            house_reads: true,
            ..base
        });
        assert!(!text.contains("https://"), "{text}");
        assert!(text.contains("No decisions or tasks recognised"));
        assert!(text.contains("the whole house can read it"));
        let text = receipt(&Receipt {
            meeting: None,
            read: &none,
            link: None,
            withdrawn: true,
            plenum: "House plenum",
            day: day(2026, 11, 15),
            house_reads: false,
            unused_day: None,
            messages: 1,
            ahead: false,
            unwritten: false,
            left: false,
            released: false,
            away: false,
        });
        assert!(text.starts_with("↩️ Withdrawn"), "{text}");
    }

    /// A withdrawn part nobody touched goes whole, also where Outline wrote a line of the
    /// bot's in its own spelling (a link's `$` as `%24`): what is the bot's is what the wiki
    /// gave back for it, as for the merge.
    #[test]
    fn a_withdrawn_part_in_outlines_spelling_is_the_bots_and_goes_whole() {
        use crate::merge::Pair;
        let head = |event: &str| {
            format!("**Posted on 16 November 2026 at 10:00** · [View in Matrix](https://matrix.to/#/!house:example.org/{event}?via=example.org)")
        };
        let pair = |chat: &str, wiki: &str| Pair {
            chat: chat.to_owned(),
            wiki: Some(wiki.to_owned()),
        };
        let pairs = [
            pair(&head("$m1"), &head("%24m1")),
            pair(
                "Beschluss: wir streichen den Keller",
                "Beschluss: wir streichen den Keller",
            ),
            pair(&head("$m2"), &head("%24m2")),
            pair(
                "Aufgabe: Ben fragt den Hausmeister",
                "Aufgabe: Ben fragt den Hausmeister",
            ),
        ];
        let section = pairs
            .iter()
            .map(|p| p.wiki.clone().unwrap())
            .collect::<Vec<_>>()
            .join("\n\n");
        let gone = ["https://matrix.to/#/!house:example.org/$m2?via=example.org".to_owned()];
        let cut = cut_withdrawn(&pairs, &section, &gone).expect("a part of it");
        assert_eq!(cut.moved, "", "nobody changed a line of it");
        assert!(cut.left_of.is_empty());
        assert_eq!(
            cut.body,
            format!("{}\n\nBeschluss: wir streichen den Keller", head("%24m1"))
        );
        assert_eq!(cut.pairs, pairs[..2]);
        // a line a person changed in it is still theirs
        let changed = section.replace("Ben fragt", "Cara fragt");
        let cut = cut_withdrawn(&pairs, &changed, &gone).expect("a part of it");
        assert_eq!(cut.moved, "Aufgabe: Cara fragt den Hausmeister");
        assert_eq!(cut.left_of, gone);
    }
}
