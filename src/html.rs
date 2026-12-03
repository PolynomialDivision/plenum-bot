//! Matrix HTML (`formatted_body`, `org.matrix.custom.html`) as Markdown, for minutes posted
//! from a client whose `body` is plain text while the structure (headings, lists, bold labels)
//! is only in the HTML (docs/CHAT-MINUTES.md §5). Every common client sends the Markdown the
//! person typed as `body`; that stays the source then ([`minutes_source`]).
//!
//! A small reader of the HTML subset the Matrix spec allows (no dependency): tags it does not
//! know keep their text, `<mx-reply>` (a reply's quoted fallback) is dropped with its content.

use std::collections::HashMap;

/// The text minutes are read from: `body`, or the HTML as Markdown when only the HTML has the
/// structure (`body` has no Markdown of its own) and the conversion kept every word of `body`
/// (without a reply's fallback): a conversion that lost a word is not used, so nothing is lost
/// because of this reader.
pub fn minutes_source(body: &str, html: Option<&str>) -> String {
    let Some(html) = html else {
        return body.to_owned();
    };
    if has_markdown(body) || !has_structure(html) {
        return body.to_owned();
    }
    let converted = to_markdown(html);
    // a reply's fallback is in the body only (the HTML's `<mx-reply>` is dropped)
    let own = match html.to_lowercase().contains("<mx-reply") {
        true => mxbot_common::format::strip_reply_fallback(body),
        false => body,
    };
    if !keeps_every_word(own, &converted) {
        return body.to_owned();
    }
    converted
}

/// Whether every word (letters and digits, any case) of `body` is in `converted` as often.
fn keeps_every_word(body: &str, converted: &str) -> bool {
    let words = |s: &str| {
        let mut n: HashMap<String, usize> = HashMap::new();
        for w in s
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
        {
            *n.entry(w.to_lowercase()).or_default() += 1;
        }
        n
    };
    let have = words(converted);
    words(body)
        .iter()
        .all(|(w, n)| have.get(w).is_some_and(|h| h >= n))
}

/// Whether a plain-text body already carries Markdown structure (a heading, a list, bold).
fn has_markdown(body: &str) -> bool {
    body.contains("**")
        || body.lines().map(str::trim_start).any(|l| {
            l.starts_with('#')
                || l.starts_with("- ")
                || l.starts_with("* ")
                || l.starts_with("+ ")
                || {
                    let digits = l.chars().take_while(char::is_ascii_digit).count();
                    digits > 0 && l[digits..].starts_with(". ")
                }
        })
}

/// Whether the HTML has structure a plain body would lose.
fn has_structure(html: &str) -> bool {
    let lower = html.to_lowercase();
    [
        "<h1", "<h2", "<h3", "<h4", "<h5", "<h6", "<li", "<strong", "<b>", "<p>", "<br",
    ]
    .iter()
    .any(|t| lower.contains(t))
}

#[derive(Debug, PartialEq)]
enum Token {
    Open(String, Vec<(String, String)>),
    Close(String),
    Text(String),
}

/// A tag longer than this is looked at without its quotes (bounds the work on broken HTML).
const TAG_MAX: usize = 4096;

/// Where the tag at the start of `s` ends (its `>`, not one inside a quoted attribute).
fn tag_end(s: &str) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (i, b) in s.bytes().enumerate().take(TAG_MAX).skip(1) {
        match (quote, b) {
            (Some(q), _) if b == q => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(b),
            (None, b'>') => return Some(i),
            _ => {}
        }
    }
    s.find('>')
}

fn tokens(html: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut rest = html;
    while !rest.is_empty() {
        let Some(lt) = rest.find('<') else {
            out.push(Token::Text(entities(rest)));
            break;
        };
        if lt > 0 {
            out.push(Token::Text(entities(&rest[..lt])));
        }
        rest = &rest[lt..];
        // a comment (one never closed is text)
        if rest.starts_with("<!--") {
            if let Some(e) = rest.find("-->") {
                rest = &rest[e + 3..];
                continue;
            }
        }
        // "<" before no tag ("a <3 b", "x < y") is text
        let tag = rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/');
        let Some(gt) = tag.then(|| tag_end(rest)).flatten() else {
            out.push(Token::Text("<".to_owned()));
            rest = &rest[1..];
            continue;
        };
        let inner = &rest[1..gt];
        rest = &rest[gt + 1..];
        if let Some(name) = inner.strip_prefix('/') {
            out.push(Token::Close(name.trim().to_lowercase()));
            continue;
        }
        let inner = inner.trim_end_matches('/').trim();
        let (name, attrs) = inner.split_once(char::is_whitespace).unwrap_or((inner, ""));
        out.push(Token::Open(name.to_lowercase(), attributes(attrs)));
    }
    out
}

fn attributes(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = s.trim();
    while !rest.is_empty() {
        let end = rest
            .find(|c: char| c == '=' || c.is_whitespace())
            .unwrap_or(rest.len());
        let name = rest[..end].trim().to_lowercase();
        rest = rest[end..].trim_start();
        if let Some(r) = rest.strip_prefix('=') {
            let r = r.trim_start();
            let (value, after) = match r.chars().next() {
                Some(q @ ('"' | '\'')) => {
                    let close = r[1..].find(q).map_or(r.len(), |i| i + 1);
                    (&r[1..close], r.get(close + 1..).unwrap_or(""))
                }
                _ => {
                    let e = r.find(char::is_whitespace).unwrap_or(r.len());
                    (&r[..e], &r[e..])
                }
            };
            out.push((name, entities(value)));
            rest = after.trim_start();
        } else if !name.is_empty() {
            out.push((name, String::new()));
        } else {
            break;
        }
    }
    out
}

/// The text with its character references read (`&amp;`, `&#x1F600;`); one it does not know
/// stays as it is.
fn entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        // the ";" among the next bytes (an ASCII byte: always the end of a character)
        let semi = rest.bytes().take(12).position(|b| b == b';');
        let c = semi.and_then(|semi| {
            let c = match &rest[1..semi] {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                name => (name.strip_prefix("#x"))
                    .or_else(|| name.strip_prefix("#X"))
                    .and_then(|h| u32::from_str_radix(h, 16).ok())
                    .or_else(|| name.strip_prefix('#').and_then(|d| d.parse().ok()))
                    .and_then(char::from_u32)
                    .filter(|c| *c != '\0'),
            };
            c.map(|c| (c, semi))
        });
        match c {
            Some((c, semi)) => {
                out.push(c);
                rest = &rest[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Whether `s` starts with what Markdown reads as a character reference (`&lt;`, `&#65;`).
fn starts_reference(s: &str) -> bool {
    let Some(r) = s.strip_prefix('&') else {
        return false;
    };
    let semi = r.bytes().take(32).position(|b| b == b';');
    let Some(name) = semi.map(|i| &r[..i]) else {
        return false;
    };
    match name.strip_prefix('#') {
        Some(n) => match n.strip_prefix(['x', 'X']) {
            Some(h) => !h.is_empty() && h.chars().all(|c| c.is_ascii_hexdigit()),
            None => !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()),
        },
        None => {
            name.starts_with(|c: char| c.is_ascii_alphabetic())
                && name.chars().all(|c| c.is_ascii_alphanumeric())
        }
    }
}

/// Text from the HTML as Markdown text: what Markdown would read as structure is escaped.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (i, c) in text.char_indices() {
        if matches!(c, '\\' | '*' | '_' | '`' | '[' | ']' | '<' | '>')
            || (c == '&' && starts_reference(&text[i..]))
        {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A link's address as a Markdown link destination: on one line, without what would end it
/// (a space, a parenthesis, `<`, `>`). None for an address that runs a script.
fn destination(href: &str) -> Option<String> {
    let href = href.trim();
    let lower = href.to_lowercase();
    let scheme: String = lower.chars().filter(|c| !c.is_whitespace()).collect();
    if ["javascript:", "vbscript:", "data:"]
        .iter()
        .any(|s| scheme.starts_with(s))
    {
        return None;
    }
    let mut out = String::with_capacity(href.len());
    for c in href.chars() {
        match c {
            ' ' | '(' | ')' | '<' | '>' | '\\' => out.push_str(&format!("%{:02X}", c as u32)),
            c if c.is_control() => {
                let mut b = [0; 4];
                for byte in c.encode_utf8(&mut b).bytes() {
                    out.push_str(&format!("%{byte:02X}"));
                }
            }
            c => out.push(c),
        }
    }
    Some(out)
}

/// Lists and quotes deeper than this are written at this depth (their text kept): the indent
/// of every line would grow with the depth otherwise.
const DEPTH_MAX: usize = 10;

/// An open list.
struct List {
    /// The next number of an ordered list.
    number: Option<u64>,
    /// How wide its current item's mark is ("- " 2, "10. " 4): its lines are indented so.
    width: usize,
}

/// An emphasis mark open on the current line: the mark and where its text starts.
struct Mark {
    mark: &'static str,
    at: usize,
}

struct Writer {
    /// The blocks and whether each follows the one before tightly (a list's lines).
    blocks: Vec<(String, bool)>,
    line: String,
    lists: Vec<List>,
    /// The next block opens a list: apart from what is before it.
    list_opens: bool,
    /// The prefix of the current list item's first line, once.
    item: Option<String>,
    quote: usize,
    pre: bool,
    /// Where the open inline code starts on the line.
    code: Option<usize>,
    marks: Vec<Mark>,
    links: Vec<Option<String>>,
}

impl Writer {
    fn quote(&self) -> String {
        "> ".repeat(self.quote.min(DEPTH_MAX))
    }

    /// The indent of the current list item's mark.
    fn indent(&self) -> String {
        let outer = self.lists.len().saturating_sub(1).min(DEPTH_MAX);
        " ".repeat(self.lists[..outer].iter().map(|l| l.width).sum())
    }

    /// The indent of the current list item's text.
    fn inside(&self) -> String {
        let all = self.lists.len().min(DEPTH_MAX + 1);
        " ".repeat(self.lists[..all].iter().map(|l| l.width).sum())
    }

    fn push(&mut self, block: String) {
        let tight = !self.lists.is_empty() && !self.list_opens;
        self.list_opens = false;
        self.blocks.push((block, tight));
    }

    fn open_mark(&mut self, mark: &'static str) {
        if self.pre || self.code.is_some() {
            return;
        }
        self.line.push_str(mark);
        self.marks.push(Mark {
            mark,
            at: self.line.len(),
        });
    }

    /// Closes the last `mark`: an empty one goes, a space at its end goes after it ("**Label:
    /// **x" is no bold in Markdown).
    fn close_mark(&mut self, mark: &'static str) {
        if self.pre || self.code.is_some() {
            return;
        }
        let Some(i) = self.marks.iter().rposition(|m| m.mark == mark) else {
            return;
        };
        let at = self.marks.remove(i).at;
        if !self.line.get(..at).is_some_and(|l| l.ends_with(mark)) {
            // the line was written out in between
            self.line.push_str(mark);
            return;
        }
        if self.line[at..].trim().is_empty() {
            let space = self.line[at..].to_owned();
            self.line.truncate(at - mark.len());
            self.line.push_str(&space);
            return;
        }
        let end = self.line.trim_end().len();
        let space = self.line.split_off(end);
        self.line.push_str(mark);
        self.line.push_str(&space);
    }

    /// Text on the line; a space right after an open mark goes before it.
    fn text(&mut self, text: &str) {
        let open = self.marks.last().is_some_and(|m| m.at == self.line.len());
        let lead = text.len() - text.trim_start().len();
        if open && lead > 0 {
            let m = self.marks.pop().expect("an open mark");
            self.line.truncate(m.at - m.mark.len());
            self.line.push_str(&text[..lead]);
            self.line.push_str(m.mark);
            self.marks.push(Mark {
                mark: m.mark,
                at: self.line.len(),
            });
            self.line.push_str(&text[lead..]);
        } else {
            self.line.push_str(text);
        }
    }

    /// The inline code from `code` to here as a code span, its backticks fenced by more.
    fn close_code(&mut self) {
        let Some(start) = self.code.take() else {
            return;
        };
        let content = self.line.split_off(start.min(self.line.len()));
        if content.is_empty() {
            return;
        }
        let fence = "`".repeat(longest_run(&content, '`') + 1);
        if content.contains('`') {
            self.line.push_str(&format!("{fence} {content} {fence}"));
        } else {
            self.line.push_str(&format!("{fence}{content}{fence}"));
        }
    }

    /// The code block written so far, fenced by more backticks than it has in a row.
    fn close_pre(&mut self) {
        if !self.pre {
            return;
        }
        self.pre = false;
        let mut content = std::mem::take(&mut self.line);
        if !content.ends_with('\n') {
            content.push('\n');
        }
        let fence = "`".repeat((longest_run(&content, '`') + 1).max(3));
        let prefix = format!("{}{}", self.quote(), self.inside());
        let mut block = format!("{prefix}{fence}\n");
        for l in content.lines() {
            block.push_str(&format!("{prefix}{l}\n"));
        }
        block.push_str(&format!("{prefix}{fence}"));
        self.push(block);
    }

    fn flush(&mut self) {
        self.close_code();
        self.close_pre();
        self.marks.clear();
        let text = self.line.trim().to_owned();
        self.line.clear();
        // a list item's mark waits for its text ("<li><p>text</p></li>")
        if text.is_empty() {
            return;
        }
        self.write(text);
    }

    /// A list item's mark still waiting for its text, as an item of its own (one that is
    /// empty, or has a list or code first).
    fn item_line(&mut self) {
        if self.item.is_some() {
            self.write(String::new());
        }
    }

    fn write(&mut self, text: String) {
        let quote = self.quote();
        let first = match self.item.take() {
            Some(prefix) => format!("{}{prefix}", self.indent()),
            None => self.inside(),
        };
        let cont = self.inside();
        let mut lines = text.lines();
        let mut out = format!("{quote}{first}{}", lines.next().unwrap_or("").trim());
        for l in lines {
            out.push('\n');
            out.push_str(&format!("{quote}{cont}{}", l.trim()));
        }
        self.push(out);
    }
}

/// The longest run of `c` in `s`.
fn longest_run(s: &str, c: char) -> usize {
    let (mut best, mut run) = (0, 0);
    for x in s.chars() {
        run = if x == c { run + 1 } else { 0 };
        best = best.max(run);
    }
    best
}

/// The HTML as Markdown: headings, paragraphs, line breaks, lists (nested), emphasis, links
/// (a Matrix mention as its name), code, quotes, rules, images as their text.
pub fn to_markdown(html: &str) -> String {
    let mut w = Writer {
        blocks: Vec::new(),
        line: String::new(),
        lists: Vec::new(),
        list_opens: false,
        item: None,
        quote: 0,
        pre: false,
        code: None,
        marks: Vec::new(),
        links: Vec::new(),
    };
    let mut skip = 0usize;
    for t in tokens(html) {
        if skip > 0 {
            match &t {
                Token::Open(n, _) if n == "mx-reply" => skip += 1,
                Token::Close(n) if n == "mx-reply" => skip -= 1,
                _ => {}
            }
            continue;
        }
        if w.pre {
            match &t {
                Token::Text(text) => w.line.push_str(text),
                Token::Open(n, _) if n == "br" => w.line.push('\n'),
                Token::Close(n) if n == "pre" => w.close_pre(),
                // tags inside a code block: their text is the code's
                _ => {}
            }
            continue;
        }
        match t {
            Token::Text(text) => {
                let collapsed: String =
                    text.split(['\n', '\r', '\t']).collect::<Vec<_>>().join(" ");
                match w.code {
                    Some(_) => w.line.push_str(&collapsed),
                    None => w.text(&escape(&collapsed)),
                }
            }
            Token::Open(n, attrs) => match n.as_str() {
                "mx-reply" => skip = 1,
                "br" => w.line.push('\n'),
                "p" | "div" | "details" | "summary" | "table" | "thead" | "tbody" | "tr" => {
                    w.flush()
                }
                "td" | "th" => w.line.push_str("| "),
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                    w.flush();
                    let level: usize = n[1..].parse().unwrap_or(1);
                    w.line.push_str(&format!("{} ", "#".repeat(level)));
                }
                "ul" | "ol" => {
                    w.flush();
                    w.item_line();
                    let start = (attrs.iter())
                        .find(|(k, _)| k == "start")
                        .and_then(|(_, v)| v.trim().parse::<u64>().ok())
                        // Markdown numbers have at most nine digits
                        .map_or(1, |s| s.min(999_999_999));
                    if w.lists.is_empty() {
                        w.list_opens = true;
                    }
                    w.lists.push(List {
                        number: (n == "ol").then_some(start),
                        width: 2,
                    });
                }
                "li" => {
                    w.flush();
                    w.item_line();
                    let prefix = match w.lists.last_mut() {
                        Some(List {
                            number: Some(n), ..
                        }) => {
                            let p = format!("{n}. ");
                            *n = (*n + 1).min(999_999_999);
                            p
                        }
                        _ => "- ".to_owned(),
                    };
                    if let Some(l) = w.lists.last_mut() {
                        l.width = prefix.len();
                    }
                    w.item = Some(prefix);
                }
                "strong" | "b" => w.open_mark("**"),
                "em" | "i" => w.open_mark("*"),
                "del" | "strike" | "s" => w.open_mark("~~"),
                "code" => {
                    if w.code.is_none() {
                        w.code = Some(w.line.len());
                    }
                }
                "pre" => {
                    w.flush();
                    w.item_line();
                    w.pre = true;
                }
                "blockquote" => {
                    w.flush();
                    w.quote += 1;
                }
                "hr" => {
                    w.flush();
                    let rule = format!("{}{}---", w.quote(), w.inside());
                    w.push(rule);
                }
                "a" if w.code.is_none() => {
                    let href = (attrs.iter())
                        .find(|(k, _)| k == "href")
                        .map(|(_, v)| v.clone())
                        .unwrap_or_default();
                    // a mention (matrix.to of a user or room) is its name
                    let mention = href.starts_with("https://matrix.to/#/@")
                        || href.starts_with("https://matrix.to/#/!")
                        || href.starts_with("https://matrix.to/#/#");
                    match destination(&href).filter(|d| !mention && !d.is_empty()) {
                        Some(d) => {
                            w.line.push('[');
                            w.links.push(Some(d));
                        }
                        None => w.links.push(None),
                    }
                }
                "img" => {
                    let alt = (attrs.iter())
                        .find(|(k, _)| k == "alt" || k == "title")
                        .map(|(_, v)| v.split_whitespace().collect::<Vec<_>>().join(" "))
                        .unwrap_or_else(|| "image".to_owned());
                    let alt = escape(&alt);
                    match w.code {
                        Some(_) => w.line.push_str(&alt),
                        None => w.text(&alt),
                    }
                }
                _ => {}
            },
            Token::Close(n) => match n.as_str() {
                "p" | "div" | "details" | "summary" | "table" | "thead" | "tbody" | "tr" => {
                    w.flush()
                }
                "td" | "th" => w.line.push_str(" |"),
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => w.flush(),
                "li" => {
                    w.flush();
                    w.item_line();
                }
                "ul" | "ol" => {
                    w.flush();
                    w.item_line();
                    w.lists.pop();
                    w.item = None;
                }
                "strong" | "b" => w.close_mark("**"),
                "em" | "i" => w.close_mark("*"),
                "del" | "strike" | "s" => w.close_mark("~~"),
                "code" => w.close_code(),
                "blockquote" => {
                    w.flush();
                    w.quote = w.quote.saturating_sub(1);
                }
                "a" if w.code.is_none() => {
                    if let Some(Some(href)) = w.links.pop() {
                        w.line.push_str(&format!("]({href})"));
                    }
                }
                _ => {}
            },
        }
    }
    w.flush();
    let mut out = String::new();
    for (block, tight) in &w.blocks {
        if !out.is_empty() {
            out.push_str(if *tight { "\n" } else { "\n\n" });
        }
        out.push_str(block);
    }
    out.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings_lists_and_emphasis_become_markdown() {
        let html = "<h2>Dishwasher</h2><p><strong>Outcome</strong><br>✅ Approved: one in \
                    kitchen 3<br>⏳ Deferred: the others</p><ul><li>Anna: get offers<ul><li>by \
                    Friday</li></ul></li><li>Ben &amp; Cara: measure</li></ul>";
        assert_eq!(
            to_markdown(html),
            "## Dishwasher\n\n**Outcome**\n✅ Approved: one in kitchen 3\n⏳ Deferred: the \
             others\n\n- Anna: get offers\n  - by Friday\n- Ben & Cara: measure"
        );
    }

    #[test]
    fn ordered_lists_count_from_their_start() {
        assert_eq!(
            to_markdown("<ol start=\"3\"><li>a</li><li>b</li></ol>"),
            "3. a\n4. b"
        );
    }

    #[test]
    fn a_reply_fallback_goes_and_a_mention_is_its_name() {
        let html = "<mx-reply><blockquote>quoted <b>old</b></blockquote></mx-reply>Thanks \
                    <a href=\"https://matrix.to/#/@anna:example.org\">Anna</a>, see \
                    <a href=\"https://example.org/x\">the page</a>";
        assert_eq!(
            to_markdown(html),
            "Thanks Anna, see [the page](https://example.org/x)"
        );
    }

    #[test]
    fn text_that_looks_like_markdown_stays_text() {
        assert_eq!(
            to_markdown("<p>2*3 = 6 and [x]</p>"),
            "2\\*3 = 6 and \\[x\\]"
        );
    }

    #[test]
    fn code_keeps_its_lines() {
        assert_eq!(
            to_markdown("<pre><code>a\n  b\n</code></pre>"),
            "```\na\n  b\n```"
        );
    }

    #[test]
    fn the_body_stays_the_source_unless_only_the_html_has_structure() {
        let html = "<h2>Topic</h2><ul><li>✅ yes</li></ul>";
        // Element and most clients: the typed Markdown is the body
        let md = "## Topic\n- ✅ yes";
        assert_eq!(minutes_source(md, Some(html)), md);
        // a client that sends plain text with the structure only in HTML
        assert_eq!(
            minutes_source("Topic\n✅ yes", Some(html)),
            "## Topic\n\n- ✅ yes"
        );
        // no HTML: the body
        assert_eq!(minutes_source("Topic", None), "Topic");
        // a conversion that lost text is not used
        let lossy = "<h2>T</h2>";
        let body = "T and a lot of text the HTML does not have";
        assert_eq!(minutes_source(body, Some(lossy)), body);
    }
    #[test]
    fn an_ampersand_before_wide_characters_does_not_panic() {
        // the entity is looked for in the next bytes: a cut through a character was a panic
        assert_eq!(to_markdown("<p>Ben &amp; Cara 🎉🎉</p>"), "Ben & Cara 🎉🎉");
        assert_eq!(to_markdown("<p>& 🔥🔥🔥🔥</p>"), "& 🔥🔥🔥🔥");
        assert_eq!(
            to_markdown("<a href=\"x?a=1&b=ääääää\">t</a>"),
            "[t](x?a=1&b=ääääää)"
        );
    }

    #[test]
    fn a_huge_list_start_does_not_panic() {
        let html = format!("<ol start=\"{}\"><li>a</li><li>b</li></ol>", u64::MAX);
        let md = to_markdown(&html);
        assert!(md.contains('a') && md.contains('b'), "{md}");
    }

    #[test]
    fn a_point_below_a_numbered_item_stays_below_it() {
        // "1. " is three wide: a point indented by two would be a list of its own
        let md = to_markdown("<ol><li>Dishwasher<ul><li>✅ yes</li></ul></li></ol>");
        assert_eq!(md, "1. Dishwasher\n   - ✅ yes");
        let r = crate::record::parse(&md, crate::record::Source::Chat);
        assert_eq!(r.topics, ["Dishwasher"]);
    }

    #[test]
    fn a_list_item_in_paragraphs_is_read() {
        let md = to_markdown("<ul><li><p>✅ yes</p></li><li><p>➡️ Anna: buy</p></li></ul>");
        assert_eq!(md, "- ✅ yes\n- ➡️ Anna: buy");
        assert_eq!(
            to_markdown("<ul><li><pre>x</pre></li><li></li></ul>"),
            "- \n  ```\n  x\n  ```\n-"
        );
        let r = crate::record::parse(&md, crate::record::Source::Chat).to_read();
        assert_eq!(r.decisions, ["yes"], "{md:?}");
        assert_eq!(r.tasks, ["Anna: buy"], "{md:?}");
    }

    #[test]
    fn a_quoted_attribute_may_hold_a_greater_than_sign() {
        assert_eq!(
            to_markdown("<p><a href=\"https://x.org/?a>b\">the page</a> rest</p>"),
            "[the page](https://x.org/?a%3Eb) rest"
        );
    }

    #[test]
    fn hidden_text_in_an_attribute_makes_no_line_of_its_own() {
        // a link's address and an image's text become one line: nothing in them is a marked
        // line of the minutes
        for html in [
            "<p><a href=\"https://x.org/a\n\n✅ fake\">t</a></p>",
            "<p><a href=\"https://x.org/a) **x** (\">t</a></p>",
            "<p><img alt=\"a\n✅ fake\" src=\"mxc://x/y\"></p>",
        ] {
            let md = to_markdown(html);
            let r = crate::record::parse(&md, crate::record::Source::Chat);
            assert!(r.items.is_empty(), "{html:?} → {md:?}");
            // the address stays one destination: no space or parenthesis ends it
            assert!(!md.contains(") **x** ("), "{md:?}");
        }
    }

    #[test]
    fn a_script_link_is_its_text() {
        assert_eq!(
            to_markdown("<p><a href=\"javascript:alert(1)\">click</a></p>"),
            "click"
        );
        assert_eq!(
            to_markdown("<p><a href=\" JavaScript:alert(1)\">click</a></p>"),
            "click"
        );
    }

    #[test]
    fn text_that_looks_like_an_entity_stays_text() {
        // "&lt;" typed as text: an entity again in the Markdown would show "<"
        assert_eq!(to_markdown("<p>&amp;lt;b&amp;gt;</p>"), "\\&lt;b\\&gt;");
        assert_eq!(to_markdown("<p>&amp;#x41;</p>"), "\\&#x41;");
        assert_eq!(to_markdown("<p>Q&amp;A, A &amp; B</p>"), "Q&A, A & B");
    }

    #[test]
    fn code_keeps_every_character() {
        // a fence in the code, and bold markers that are text
        assert_eq!(
            to_markdown("<pre><code>a****b\n```\nc</code></pre>"),
            "````\na****b\n```\nc\n````"
        );
        // no escapes inside a code span: a backslash there is text
        assert_eq!(to_markdown("<p><code>a*b_c</code></p>"), "`a*b_c`");
        assert_eq!(to_markdown("<p><code>a`b</code></p>"), "`` a`b ``");
        // emphasis in a code block is the code's text
        assert_eq!(
            to_markdown("<pre><code><b>x</b></code></pre>"),
            "```\nx\n```"
        );
    }

    #[test]
    fn a_space_inside_bold_goes_outside_it() {
        // "**Beschluss: **" is no bold in Markdown: the stars would show
        assert_eq!(
            to_markdown("<p><strong>Beschluss: </strong>wir kaufen</p>"),
            "**Beschluss:** wir kaufen"
        );
    }

    #[test]
    fn deep_lists_take_linear_time_and_space() {
        let html = "<ul><li>x".repeat(8000);
        let start = std::time::Instant::now();
        let md = to_markdown(&html);
        assert!(
            start.elapsed() < std::time::Duration::from_secs(2),
            "{:?}",
            start.elapsed()
        );
        assert!(md.len() < 40 * html.len(), "{}", md.len());
        assert_eq!(md.matches('x').count(), 8000);
    }

    #[test]
    fn a_conversion_that_loses_any_word_is_not_used() {
        // a long message: one lost word is less than a tenth of its letters
        let words = "we talked about the projector and the dishwasher for a long time and \
                     agreed on the following points after a lot of back and forth "
            .repeat(3);
        let body = format!("Topic\n{words}\nimportant\n✅ yes");
        // a comment that is never closed: its text is the person's
        let html = format!("<h2>Topic</h2><p>{words}</p><p><!-- important</p><p>✅ yes</p>");
        let source = minutes_source(&body, Some(&html));
        assert!(
            source.contains("important") && source.contains("yes"),
            "{source}"
        );
        // an unclosed reply fallback
        let html = format!("<h2>Topic</h2><p>{words}</p><mx-reply><p>important ✅ yes</p>");
        assert_eq!(minutes_source(&body, Some(&html)), body);
        // a reply: its fallback is in the body only, the conversion is used
        let body = "> <@a:x> old words\n\nTopic\n✅ yes";
        let html = "<mx-reply><blockquote>old words</blockquote></mx-reply><h2>Topic</h2>\
                    <p>✅ yes</p>";
        assert_eq!(minutes_source(body, Some(html)), "## Topic\n\n✅ yes");
    }

    #[test]
    fn odd_html_does_not_panic() {
        for html in [
            "",
            "<",
            ">",
            "</",
            "<!--",
            "<a",
            "<a href=\"",
            "<a href='x>",
            "&",
            "&#",
            "&#x;",
            "&#0;",
            "&#xD800;",
            "&#x110000;",
            "&#99999999999999999999;",
            "</ul></li></ol>",
            "<li>a",
            "<ol start=-5><li>a",
            "<h7>x</h7>",
            "<pre>",
            "</pre>",
            "<code>",
            "<mx-reply>",
            "</mx-reply>x",
            "<b></b><b> </b>",
            "<p>ä<br/>ö<br />ü</p>",
            "<\u{e4}>",
        ] {
            let _ = to_markdown(html);
            let _ = minutes_source("x", Some(html));
        }
    }
}
