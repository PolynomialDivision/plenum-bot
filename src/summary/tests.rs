//! The result box on minutes in the shapes people write them (invented content). Each case
//! is a directory of `cases/`: `chat.md` (minutes as posted in a room) or `wiki.md` (a page
//! as Outline gives it), or both, and `result.md`, the box they give (empty: none). A new
//! case needs only its directory.

use super::*;
use crate::record::{parse, Source};

fn result_of(text: &str, source: Source) -> String {
    result_box(&decisions(&[&parse(text, source)])).unwrap_or_default()
}

fn cases() -> Vec<std::path::PathBuf> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/summary/cases");
    let mut cases: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .collect();
    cases.sort();
    cases
}

#[test]
fn every_case_gives_its_result() {
    let cases = cases();
    assert!(!cases.is_empty());
    for case in cases {
        let name = case.file_name().unwrap().to_string_lossy().into_owned();
        let want = std::fs::read_to_string(case.join("result.md"))
            .unwrap_or_else(|e| panic!("{name}: result.md: {e}"));
        let mut read = 0;
        for (file, source) in [("chat.md", Source::Chat), ("wiki.md", Source::Wiki)] {
            let Ok(text) = std::fs::read_to_string(case.join(file)) else {
                continue;
            };
            read += 1;
            assert_eq!(
                result_of(&text, source).trim_end(),
                want.trim_end(),
                "{name}/{file}"
            );
        }
        assert!(read > 0, "{name}: neither chat.md nor wiki.md");
    }
}

fn case(name: &str, file: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/summary/cases")
        .join(name)
        .join(file);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The statements of a result box, without their topics.
fn statements(result: &str) -> Vec<&str> {
    result
        .lines()
        .filter(|l| l.trim_start().starts_with("- "))
        .collect()
}

/// The minutes of 6 December (their shape; invented content): two decisions' groups, five
/// statements. The empty "✅ Approved:" has its four indented lines, each a statement with
/// its amount, place, condition and limit; the discussion, the info, the tasks and the
/// deferred purchase are none.
#[test]
fn an_empty_approved_line_has_the_indented_lines_below_it() {
    let groups = decisions(&[&parse(&case("house-dec-block", "chat.md"), Source::Chat)]);
    let shape: Vec<(Option<&str>, usize)> = groups
        .iter()
        .map(|g| (g.topic.as_deref(), g.decisions.len()))
        .collect();
    assert_eq!(
        shape,
        [(Some("Urgent room situation"), 1), (Some("Dryer"), 4)]
    );
    let dryer: Vec<&str> = (groups[1].decisions.iter())
        .map(|d| d.text.as_str())
        .collect();
    assert!(dryer[0].contains("approx. 1000 €"), "{dryer:?}");
    assert!(dryer[1].contains("third bathroom"), "{dryer:?}");
    assert!(dryer[2].contains("(bathroom only in winter)"), "{dryer:?}");
    assert!(dryer[3].contains("fire/smoke alarm"), "{dryer:?}");
    assert!(groups
        .iter()
        .all(|g| g.decisions.iter().all(|d| d.kind == Kind::Approved)));
}

/// The same minutes typed otherwise give the same result: Windows line ends, tabs, three
/// spaces, real list points, no empty line after the label, an empty line before the next
/// topic, German words.
#[test]
fn the_block_is_read_however_it_was_typed() {
    let text = case("house-dec-block", "chat.md");
    let want = case("house-dec-block", "result.md");
    let variants = [
        ("crlf", text.replace('\n', "\r\n")),
        ("tabs", text.replace("\n    ", "\n\t")),
        ("three spaces", text.replace("\n    ", "\n   ")),
        ("list points", text.replace("\n    ", "\n- ")),
        ("stars", text.replace("\n    ", "\n* ")),
        (
            "no empty line",
            text.replace("✅ Approved:\n\n", "✅ Approved:\n"),
        ),
        (
            "an empty line before the next topic",
            text.replace("\n3. Water heater", "\n\n3. Water heater"),
        ),
        (
            "bold label",
            text.replace("✅ Approved:", "✅ **Approved:**"),
        ),
        (
            "without the mark",
            text.replace("✅ Approved:\n\n", "Approved:\n\n"),
        ),
    ];
    for (name, variant) in variants {
        assert_eq!(
            result_of(&variant, Source::Chat).trim_end(),
            want.trim_end(),
            "{name}"
        );
    }
    let german = text
        .replace("✅ Approved:", "✅ Beschlossen:")
        .replace("Outcome", "Ergebnis")
        .replace("Background", "Hintergrund")
        .replace("Discussion Notes", "Diskussion")
        .replace("⏳ Deferred:", "⏳ Vertagt:");
    assert_eq!(
        result_of(&german, Source::Chat).trim_end(),
        want.trim_end(),
        "german"
    );
}

/// What makes the block is its label: without it the indented lines are text, and with
/// nothing below it the label is nothing.
#[test]
fn indented_lines_are_decisions_only_below_their_label() {
    let text = case("house-dec-block", "chat.md");
    let only = |result: String| -> Vec<String> {
        statements(&result)
            .iter()
            .map(|s| (*s).to_owned())
            .collect()
    };
    let unlabelled = text.replace("✅ Approved:\n\n", "\n");
    assert_eq!(
        only(result_of(&unlabelled, Source::Chat)),
        ["- ✅ the described room change is fine, the move can start tomorrow."]
    );
    let other_label = text.replace("✅ Approved:\n\n", "🗒️ Info:\n\n");
    assert_eq!(only(result_of(&other_label, Source::Chat)).len(), 1);
    let cut = &text[..text.find("    We buy").unwrap()];
    assert_eq!(only(result_of(cut, Source::Chat)).len(), 1);
    // the lines of the discussion are indented too, and none of them is a decision
    assert!(!result_of(&text, Source::Chat).contains("budget plan"));
    assert!(!result_of(&text, Source::Chat).contains("forbidden"));
}

/// The page's copy of the minutes ([`crate::minutes::to_wiki`]) has the same decisions as the
/// message, and the same topics where the minutes mark them (a heading, bold, a colon, a
/// number). A title that is only a line of its own is one in the message alone: on the page
/// every line is a paragraph, and nothing tells it from a remark.
#[test]
fn the_wiki_copy_of_minutes_gives_the_same_result() {
    for (name, topics_too) in [
        ("house-dec-block", true),
        ("german-labels", true),
        ("nested-details", true),
        ("lists-of-other-things", false),
        ("marks-and-remarks", false),
        ("words-are-no-decision", true),
    ] {
        let text = case(name, "chat.md");
        let page = crate::minutes::to_wiki(&text);
        let (on_page, in_chat) = (
            result_of(&page, Source::Wiki),
            result_of(&text, Source::Chat),
        );
        assert_eq!(
            statements(&on_page),
            statements(&in_chat),
            "{name}:\n{page}"
        );
        if topics_too {
            assert_eq!(on_page, in_chat, "{name}:\n{page}");
        }
        // the indented lines are points on the page, none of them a code block
        assert!(!page.contains("\n    We buy"), "{name}:\n{page}");
    }
}

/// A client that sends the structure only as HTML (`formatted_body`) gives the same result.
#[test]
fn minutes_sent_as_html_give_the_same_result() {
    let body = "Minutes 3 May\nBins\nApproved: the yellow bin gets a second lid\n\
                Discussion\nDecision: none of this was decided\nFridge\nRejected: a third fridge";
    let html = "<h1>Minutes 3 May</h1><h2>Bins</h2><p>Approved: the yellow bin gets a second \
                lid</p><p><strong>Discussion</strong></p><ul><li>Decision: none of this was \
                decided</li></ul><h2>Fridge</h2><p>Rejected: a third fridge</p>";
    let text = crate::html::minutes_source(body, Some(html));
    assert_eq!(
        statements(&result_of(&text, Source::Chat)),
        [
            "- ✅ the yellow bin gets a second lid",
            "- ❌ Rejected: a third fridge"
        ],
        "{text}"
    );
}

/// The templates as the bot makes them, with nothing written into them, give no box.
#[test]
fn an_unfilled_template_gives_no_result() {
    assert_eq!(
        result_of(crate::protocol::DEFAULT_CHAT_TEMPLATE, Source::Chat),
        ""
    );
    assert_eq!(
        result_of(crate::protocol::DEFAULT_TEMPLATE, Source::Wiki),
        ""
    );
    assert_eq!(result_of("", Source::Chat), "");
    assert_eq!(
        result_of("Minutes\n\n✅ Approved:\n\nDecision:\n- \n", Source::Chat),
        ""
    );
}

/// A decision that was withdrawn by saying the opposite of the same words is left out with
/// its opposite; one written twice is there once.
#[test]
fn contradictions_are_left_out_and_repeats_are_one() {
    let text = "Minutes\n\nApproved: we buy a dryer\nApproved: We buy a dryer.\n\
                Approved: we paint the hall\nRejected: we paint the hall!";
    assert_eq!(
        statements(&result_of(text, Source::Chat)),
        ["- ✅ we buy a dryer"]
    );
}

/// The words of the minutes are text in the box: they format nothing, link nowhere, mention
/// nobody and cannot end the box.
#[test]
fn the_minutes_words_cannot_break_the_box() {
    let text = "Minutes\n\nApproved: **all** of [this](https://evil.example) <b>now</b> # x\n\
                Approved: :::\n\
                - Approved: the rest\n  - ::: and `code`\n  - @[Ben](mention://1/user/2) asks";
    let result = result_of(text, Source::Chat);
    assert!(result.starts_with(":::success\n"), "{result}");
    assert!(result.ends_with("\n:::"), "{result}");
    // exactly one line opens the box and one closes it
    let fences = result
        .lines()
        .filter(|l| l.trim_start().starts_with(":::"))
        .count();
    assert_eq!(fences, 2, "{result}");
    assert!(!result.contains("](https://evil.example)"), "{result}");
    assert!(!result.contains("mention://"), "{result}");
    assert!(crate::page::has_box(&result));
    assert_eq!(crate::page::box_range(&result), Some(0..result.len()));
}

/// The decisions of the page and of its chat minutes are one result, a decision both have
/// once.
#[test]
fn the_page_and_its_chat_minutes_give_one_result() {
    let page = parse("### Bins\n\n**Outcome**\n\n✅ a second lid\n", Source::Wiki);
    let chat = parse(
        "Minutes\n\nBins:\n✅ a second lid\n✅ emptied on Mondays",
        Source::Chat,
    );
    let groups = decisions(&[&page, &chat]);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].decisions.len(), 2);
}
