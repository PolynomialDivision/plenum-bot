//! The reader on full minutes (invented content, in the shape real ones have) and on the same
//! minutes written in other ways: what a person marked is read, as often as they marked it,
//! under the topic they wrote it in; nothing else is made up.

use super::*;

const FULL: &str = include_str!("fixtures/plenum-full.md");
const NUMBERED_EN: &str = include_str!("fixtures/variant-numbered-en.md");
const BOLD_DE: &str = include_str!("fixtures/variant-bold-de.md");
const FREETEXT: &str = include_str!("fixtures/freetext.md");
const WIKI_PAGE: &str = include_str!("fixtures/wiki-page.md");

fn items(r: &Record, kind: Kind) -> Vec<(String, String)> {
    r.of(kind)
        .map(|i| (i.topic.clone().unwrap_or_default(), i.text.clone()))
        .collect()
}

fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect()
}

#[test]
fn the_full_minutes() {
    let r = parse(FULL, Source::Chat);
    assert_eq!(
        r.topics,
        [
            "Keller AG",
            "Geschirrspüler",
            "Beamer",
            "Garden Tools",
            "Gartenparty"
        ]
    );
    // the dishwasher: one installation decided, the others deferred, each on its own
    assert_eq!(
        items(&r, Kind::Approved),
        pairs(&[
            (
                "Geschirrspüler",
                "ein Geschirrspüler für Küche 3 wird installiert (bis 650 €)"
            ),
            ("Beamer", "Zwischenlösung: zweiter Fernseher im Keller"),
        ])
    );
    assert_eq!(
        items(&r, Kind::Deferred),
        pairs(&[
            (
                "Geschirrspüler",
                "weitere Installationen in Küche 1 und 4, erst Erfahrungen sammeln"
            ),
            // the projector: its purchase deferred, while an interim solution was decided above
            ("Beamer", "Anschaffung verschoben bis Frühjahr"),
        ])
    );
    assert_eq!(
        items(&r, Kind::Task),
        pairs(&[
            (
                "Geschirrspüler",
                "Ben – Elektriker beauftragen – bis 15.12."
            ),
            ("Beamer", "Cara kauft den Fernseher"),
            (
                "Beamer",
                "Dan fragt beim Vermieter nach einer Steckdose im Keller"
            ),
            ("Garden Tools", "Anna – neuen Rasenmäher aussuchen"),
            // a supporter is wanted: nobody is made responsible for it
            (
                "Garden Tools",
                "unterstützende Person gesucht (meldet euch bei Anna)"
            ),
            ("Gartenparty", "Emil: Nachbarn informieren"),
            ("Gartenparty", "Emil: Getränke organisieren"),
        ])
    );
    assert_eq!(
        items(&r, Kind::Compromise),
        pairs(&[(
            "Gartenparty",
            "Party am 20.6., Musik draußen nur bis 22 Uhr"
        )])
    );
    assert_eq!(
        items(&r, Kind::Rejected),
        pairs(&[("Gartenparty", "Live-Band")])
    );
    assert_eq!(
        items(&r, Kind::Question),
        pairs(&[("Garden Tools", "Wer verwaltet das Werkzeug-Budget?")])
    );
    // "Anna kümmert sich, sucht aber Unterstützung" is a note, not a task
    assert!(!r.items.iter().any(|i| i.text.contains("kümmert sich")));
    assert_eq!(
        r.agenda,
        [
            "Keller AG",
            "Geschirrspüler",
            "Beamer",
            "Garden Tools",
            "Gartenparty",
            "Fahrradkeller"
        ]
    );
    // on the agenda, with no notes
    assert_eq!(r.agenda_without_notes(), ["Fahrradkeller"]);
    assert_eq!(r.next, ["Fahrradkeller", "Heizungsablesung"]);
    let read = r.to_read();
    assert_eq!(
        read.decisions,
        [
            // it names its topic already
            "ein Geschirrspüler für Küche 3 wird installiert (bis 650 €)",
            "Beamer: Zwischenlösung: zweiter Fernseher im Keller",
            "🤝 Gartenparty: Party am 20.6., Musik draußen nur bis 22 Uhr",
            "❌ Gartenparty: Live-Band",
        ]
    );
    assert_eq!(
        read.postponed,
        [
            "Geschirrspüler: weitere Installationen in Küche 1 und 4, erst Erfahrungen sammeln",
            "Beamer: Anschaffung verschoben bis Frühjahr",
            "Fahrradkeller",
            "Heizungsablesung",
        ]
    );
    assert_eq!(read.tasks.len(), 7);
}

#[test]
fn the_same_minutes_as_numbered_points_in_english() {
    let r = parse(NUMBERED_EN, Source::Chat);
    assert_eq!(
        r.topics,
        [
            "Keller AG",
            "Dishwasher",
            "Projector",
            "Garden tools",
            "Garden party"
        ]
    );
    assert_eq!(
        items(&r, Kind::Approved),
        pairs(&[
            (
                "Dishwasher",
                "install one dishwasher in kitchen 3 (up to 650 €)"
            ),
            (
                "Projector",
                "interim solution: a second screen in the basement"
            ),
        ])
    );
    assert_eq!(
        items(&r, Kind::Deferred),
        pairs(&[
            (
                "Dishwasher",
                "further installations postponed until we know how it works"
            ),
            ("Projector", "buying a projector: deferred to spring"),
        ])
    );
    assert_eq!(
        items(&r, Kind::Task),
        pairs(&[
            // a task right below a decision
            ("Dishwasher", "Ben: book the electrician by 15 Dec"),
            ("Projector", "Cara buys the screen"),
            ("Projector", "Dan asks the landlord about a socket"),
            ("Garden tools", "someone to support Anna (nobody yet)"),
        ])
    );
    assert_eq!(
        items(&r, Kind::Rejected),
        pairs(&[("Garden party", "live band rejected")])
    );
    assert_eq!(items(&r, Kind::Compromise).len(), 1);
    assert_eq!(r.next, ["Bike cellar"]);
}

#[test]
fn the_same_minutes_with_bold_topics_and_german_labels() {
    let r = parse(BOLD_DE, Source::Chat);
    assert_eq!(r.topics, ["Geschirrspüler", "Beamer", "Gartenzeug"]);
    assert_eq!(
        items(&r, Kind::Approved),
        pairs(&[
            ("Geschirrspüler", "Küche 3 bekommt einen Geschirrspüler."),
            ("Beamer", "Fernseher als Zwischenlösung"),
        ])
    );
    assert_eq!(
        items(&r, Kind::Deferred),
        pairs(&[
            ("Geschirrspüler", "Küche 1 und 4."),
            ("Beamer", "Kauf eines Beamers"),
        ])
    );
    assert_eq!(
        items(&r, Kind::Task),
        pairs(&[
            ("Geschirrspüler", "Ben beauftragt den Elektriker."),
            ("Gartenzeug", "Anna sucht einen Rasenmäher aus"),
            ("Gartenzeug", "Unterstützung für Anna gesucht"),
        ])
    );
    assert_eq!(
        items(&r, Kind::Question),
        pairs(&[("Gartenzeug", "Wer verwaltet das Budget?")])
    );
    // attendance and who wrote the minutes are not read; the next date is no topic
    assert!(!r.items.iter().any(|i| i.text.contains("Anna, Ben")));
    assert!(r.next.is_empty());
}

#[test]
fn free_text_has_no_decisions_and_is_not_empty() {
    let r = parse(FREETEXT, Source::Chat);
    assert!(r.items.is_empty(), "{:?}", r.items);
    assert!(r.substance >= 3);
}

#[test]
fn a_page_in_the_wiki_is_read_the_same_way() {
    let r = parse(WIKI_PAGE, Source::Wiki);
    assert_eq!(r.topics, ["Dishwasher", "Projector"]);
    assert_eq!(
        items(&r, Kind::Approved),
        pairs(&[("Dishwasher", "one dishwasher in kitchen 3")])
    );
    // Shift-Enter continues the line it is in; "Result: not reached" puts its topic off,
    // as `page::topics` reads it
    assert_eq!(
        items(&r, Kind::Deferred),
        pairs(&[
            (
                "Dishwasher",
                "kitchens 1 and 4 we want to see how it works first"
            ),
            ("Projector", "Projector"),
        ])
    );
    assert_eq!(
        items(&r, Kind::Task),
        pairs(&[
            ("Dishwasher", "Ben – book the electrician"),
            ("", "Cara: buy a screen (since 15 Nov 2026)"),
        ])
    );
    assert_eq!(
        items(&r, Kind::Done),
        pairs(&[("", "Dan: ask the landlord")])
    );
    // the help text under "Tasks" is no task
    assert!(!r.items.iter().any(|i| i.text.starts_with("A task is")));
}

#[test]
fn variation_selectors_and_spaces_do_not_matter() {
    for line in [
        "✅ yes",
        "✅\u{fe0f} yes",
        "✅\u{fe0f}\u{a0}yes",
        "  ✅   yes",
        "- ✅ yes",
        "* ✅ yes",
    ] {
        let r = parse(&format!("## T\n{line}"), Source::Chat);
        assert_eq!(
            items(&r, Kind::Approved),
            pairs(&[("T", "yes")]),
            "{line:?}"
        );
    }
}

#[test]
fn labels_with_typos_and_in_both_languages() {
    for (label, kind) in [
        ("Entscheidng", Kind::Approved),
        ("Beschlus", Kind::Approved),
        ("Decisons", Kind::Approved),
        ("Aufgabn", Kind::Task),
        ("Action items", Kind::Task),
        ("To Do", Kind::Task),
        ("TODO", Kind::Task),
        ("To-Dos", Kind::Task),
        ("Abgelehnt", Kind::Rejected),
        ("Rejected", Kind::Rejected),
        ("Vertagt", Kind::Deferred),
        ("Postponed", Kind::Deferred),
        ("Kompromiss", Kind::Compromise),
        ("Offene Fragen", Kind::Question),
        ("Wichtig", Kind::Info),
    ] {
        for text in [
            format!("{label}: the thing"),
            format!("**{label}:** the thing"),
            format!("**{label}**\nthe thing"),
            format!("### {label}\n- the thing"),
            format!("{label}:\n\n- the thing"),
        ] {
            let r = parse(&text, Source::Chat);
            assert_eq!(
                r.items
                    .iter()
                    .map(|i| (i.kind, i.topic.clone(), i.text.as_str()))
                    .collect::<Vec<_>>(),
                [(kind, None, "the thing")],
                "{text:?}"
            );
        }
    }
}

#[test]
fn short_words_are_not_guessed_as_labels() {
    // "Kosten" is no typo of "Konsens", "Anna" none of "Agenda"
    let r = parse("Kosten: 650 €\nAnna: was there", Source::Chat);
    assert!(r.items.is_empty(), "{:?}", r.items);
}

#[test]
fn a_section_ends_where_the_minutes_go_on() {
    let r = parse(
        "Beschlüsse:\n- A\n- B\nWir haben noch über X geredet.\n\nC",
        Source::Chat,
    );
    assert_eq!(r.to_read().decisions, ["A", "B"]);
    let r = parse("Beschluss:\nA\nB\n\nfree text", Source::Chat);
    assert_eq!(r.to_read().decisions, ["A", "B"]);
    // a label whose list follows after an empty line
    let r = parse("## Beschlüsse\n\n- A\n- B", Source::Chat);
    assert_eq!(r.to_read().decisions, ["A", "B"]);
}

#[test]
fn a_bare_marker_or_template_line_is_nothing() {
    let template = "Minutes House plenum 13 December 2026\n\n## Dishwasher\n✅ \n❌ \n⏳ \n➡️ \n\n## Next plenum\n- ";
    let r = parse(template, Source::Chat);
    assert!(r.items.is_empty(), "{:?}", r.items);
    assert_eq!(r.substance, 0);
    assert!(r.next.is_empty());
    // "keine", "none", "-", "…" under a label
    let r = parse(
        "Decisions: none\nAufgaben: keine\nVertagt:\n- nichts\nTasks: …",
        Source::Chat,
    );
    assert_eq!(r.to_read(), Read::default());
}

#[test]
fn the_next_meetings_date_is_no_topic() {
    let r = parse(
        "Nächstes Plenum: 22.11., 19 Uhr\nVerschoben: auf den 22.11.",
        Source::Chat,
    );
    assert_eq!(r.to_read(), Read::default());
    let r = parse("Vertagt: Werkzeugregal", Source::Chat);
    assert_eq!(r.to_read().postponed, ["Werkzeugregal"]);
}

#[test]
fn code_blocks_and_tables_are_not_read() {
    let r = parse(
        "```\nBeschluss: no\n```\n\n| a | b |\n|---|---|\n| ✅ x | y |\n\nBeschluss: yes",
        Source::Chat,
    );
    assert_eq!(r.to_read().decisions, ["yes"]);
}

#[test]
fn checkboxes_are_tasks_and_done_and_the_templates_open_ones_under_done_are_neither() {
    let r = parse(
        "- [ ] Anna: buy\n- [x] Ben: call\nDone:\n- [ ] Cara: old",
        Source::Chat,
    );
    let read = r.to_read();
    assert_eq!(read.tasks, ["Anna: buy"]);
    assert_eq!(read.done, ["Ben: call"]);
}

#[test]
fn a_section_after_all_topics_is_about_none_of_them() {
    // the old template: topics first, then "Decisions:" and "Postponed:" for the whole meeting
    let r = parse(
        "## Bins\nWe buy yellow ones.\n\nDecisions:\n- A new rota\n\nPostponed:\n- Garden party",
        Source::Chat,
    );
    assert_eq!(r.to_read().decisions, ["A new rota"]);
    assert_eq!(r.to_read().postponed, ["Garden party"]);
    // a marked line under the topic is about it
    let r = parse("## Bins\n✅ yellow ones\nVertagt: the rota", Source::Chat);
    assert_eq!(r.to_read().decisions, ["Bins: yellow ones"]);
    assert_eq!(r.to_read().postponed, ["Bins: the rota"]);
}

#[test]
fn a_topic_with_a_marker_after_its_name() {
    let r = parse("Projector: ✅ a screen\nWasher: ⏳ next time", Source::Chat);
    assert_eq!(r.to_read().decisions, ["Projector: a screen"],);
    assert_eq!(r.to_read().postponed, ["Washer: next time"]);
}

#[test]
fn the_title_line_is_no_topic() {
    for t in [
        "# Protokoll Hausplenum 22.11.",
        "**Minutes 22 Nov**",
        "Protokoll 22.11.",
    ] {
        let r = parse(&format!("{t}\n## Projector\n✅ yes"), Source::Chat);
        assert_eq!(r.topics, ["Projector"], "{t}");
    }
}

/// A small generator of minutes-like text: no input makes the reader panic, and every item it
/// reads is text of the input (nothing is made up).
#[test]
fn any_text_is_read_without_panic_and_nothing_is_made_up() {
    const PIECES: &[&str] = &[
        "## ",
        "### ",
        "# ",
        "- ",
        "  - ",
        "1. ",
        "**",
        "*",
        "_",
        "✅",
        "❌",
        "⏳",
        "🤝",
        "➡️",
        "❓",
        "\u{fe0f}",
        "Beschluss",
        "Decision",
        "Aufgaben",
        "TODO",
        ":",
        " ",
        "\n",
        "\n\n",
        "Anna",
        "Küche 3",
        "`",
        "```",
        "|",
        "[ ] ",
        "[x] ",
        "\\",
        "\\n",
        ">",
        "Next plenum",
        "Agenda",
        "…",
        "(",
        ")",
        "–",
        "Protokoll",
    ];
    let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for _ in 0..3000 {
        let n = (next() % 40) as usize;
        let text: String = (0..n)
            .map(|_| PIECES[(next() % PIECES.len() as u64) as usize])
            .collect();
        for source in [Source::Chat, Source::Wiki] {
            let r = parse(&text, source);
            let letters =
                |s: &str| -> String { s.chars().filter(|c| c.is_alphanumeric()).collect() };
            // in the wiki a literal "\\n" is a line break (Shift-Enter), in the chat text
            let all = match source {
                Source::Wiki => letters(&text.replace("\\n", " ")),
                Source::Chat => letters(&text),
            };
            for i in &r.items {
                let t = letters(&i.text);
                assert!(all.contains(&t), "{:?} not in {text:?}", i.text);
            }
        }
    }
}

/// These minutes read the same from their section on the page (`minutes::to_wiki`) as from
/// the message. That does not hold for every text: the wiki's Markdown has no empty lines, and
/// in a message an empty line ends a section. So what a section says is never read from the
/// section alone while it can be laid against its messages
/// (`minutes::with_wiki_changes`, tested there); this is what is left when it cannot.
#[test]
fn the_section_on_the_page_reads_like_its_message() {
    const SAMPLE: &str = "Protokoll Hausplenum 15.11.\nAnwesend: Anna, Ben, Cara\n\nFahrradkeller: zu voll, jedes Rad bekommt ein Namensschild.\nBeschluss: Räder ohne Schild kommen im Januar in die Werkstatt.\nAufgabe: Anna besorgt Schilder bis 30.11.\nVertagt: Werkzeugregal";
    for (name, text) in [
        ("22 November", FULL),
        ("numbered", NUMBERED_EN),
        ("bold", BOLD_DE),
        ("free text", FREETEXT),
        ("sample", SAMPLE),
    ] {
        let chat = parse(text, Source::Chat);
        let wiki = parse(&crate::minutes::to_wiki(text), Source::Wiki);
        let all = |r: &Record| -> Vec<(Kind, String, String)> {
            (r.items.iter())
                .map(|i| (i.kind, i.topic.clone().unwrap_or_default(), i.text.clone()))
                .collect()
        };
        assert_eq!(all(&wiki), all(&chat), "{name}");
        assert_eq!(wiki.to_read(), chat.to_read(), "{name}");
        assert_eq!(wiki.next, chat.next, "{name}");
    }
}

#[test]
fn ordinary_words_one_letter_from_a_label_are_no_label() {
    // each is a word of its own, a substitution or a letter more at the front away from a label
    // ("Ausgabe"/"Aufgabe", "Reinigung"/"Einigung", "Geschlossen"/"Beschlossen", "Aktion"/
    // "Action", "Tables"/"Tabled", "Aufgehoben"/"Aufgeschoben", "Angeschlossen"/"Abgeschlossen")
    for line in [
        "Ausgabe: 50 € für Farbe",
        "Ausgaben: 120 € für Farbe",
        "Reinigung: das Bad jeden Samstag",
        "Geschlossen: Fahrradkeller ab 1.12.",
        "Angekommen: das Paket für Anna",
        "Abgenommen: die alte Lampe",
        "Aktion: Hausputz am Samstag",
        "Auction: the old sofa",
        "Tables: two new ones from the flea market",
        "Aufgehoben: das alte Rauchverbot",
        "Angeschlossen: die neue Waschmaschine",
        "Revolution: in the kitchen",
        "Wer macht das: keiner weiß es",
        "Nicht angekommen: das Paket",
    ] {
        for text in [
            format!("## Keller\n{line}"),
            format!(
                "## Keller\n**{}**\n- Anna",
                line.split(':').next().unwrap_or("")
            ),
        ] {
            let r = parse(&text, Source::Chat);
            assert_eq!(r.to_read(), Read::default(), "{text:?}");
        }
    }
    // a typo of a dropped, added or swapped letter is still forgiven
    for (label, kind) in [
        ("Beschlus", Kind::Approved),
        ("Beschhluss", Kind::Approved),
        ("Aufgbae", Kind::Task),
        ("Vertgat", Kind::Deferred),
    ] {
        let r = parse(&format!("{label}: the thing"), Source::Chat);
        assert_eq!(items(&r, kind), pairs(&[("", "the thing")]), "{label}");
    }
}

#[test]
fn a_topic_title_whose_letters_change_length_in_lower_case() {
    // "ẞ" and the Kelvin sign are shorter in lower case: no panic, no letter lost
    let r = parse("## TOP \u{212a}\n✅ yes", Source::Chat);
    assert_eq!(r.topics, ["\u{212a}"]);
    let r = parse("## TOP STRAẞE\n✅ yes", Source::Chat);
    assert_eq!(r.topics, ["STRAẞE"]);
    let r = parse("## TOP 3: STRAẞENFEST\n✅ yes", Source::Chat);
    assert_eq!(r.topics, ["STRAẞENFEST"]);
    // and longer ("İ")
    let r = parse("## TOP İİİİİİ\n✅ yes", Source::Chat);
    assert_eq!(r.topics, ["İİİİİİ"]);
}

#[test]
fn the_next_plenums_day_and_place_are_no_topic() {
    for text in [
        "Nächstes Plenum: Sonntag, 13.12., 19 Uhr",
        "Nächstes Plenum: 13. Dezember bei Anna",
        "Nächstes Plenum: Donnerstag 18 Uhr im Gemeinschaftsraum",
        "Next plenum: 13 December",
        "Next plenum: Sunday at 7 pm",
        "Next plenum: 13/12 19:00, kitchen 3",
    ] {
        let r = parse(text, Source::Chat);
        assert_eq!(r.to_read(), Read::default(), "{text:?}");
        assert!(r.next.is_empty(), "{text:?}");
    }
    let r = parse("Nächstes Plenum: Fahrradkeller", Source::Chat);
    assert_eq!(r.next, ["Fahrradkeller"]);
    // under the label as a list, a point with a day is still a topic
    let r = parse(
        "Nächstes Plenum:\n- Heizungsablesung am 15.1.\n- Sonntag, 19 Uhr",
        Source::Chat,
    );
    assert_eq!(r.next, ["Heizungsablesung am 15.1."]);
}

#[test]
fn another_meeting_is_not_the_next_plenum() {
    for text in [
        "Beim nächsten Treffen mit der Hausverwaltung: Heizung ansprechen",
        "Nextcloud-Meeting: Passwörter ändern",
        "Next meeting with the landlord: the heating",
    ] {
        let r = parse(text, Source::Chat);
        assert_eq!(r.to_read(), Read::default(), "{text:?}");
    }
    for text in [
        "Nächstes Plenum: Fahrradkeller",
        "Next plenum – agenda: Fahrradkeller",
        "Themen fürs nächste Plenum: Fahrradkeller",
        "Beim nächsten Plenum: Fahrradkeller",
    ] {
        assert_eq!(
            parse(text, Source::Chat).next,
            ["Fahrradkeller"],
            "{text:?}"
        );
    }
}

#[test]
fn an_empty_section_ends_at_a_gap_unless_its_list_follows() {
    // the template's label left empty, the minutes go on after an empty line
    let r = parse(
        "## Keller\nAufgaben:\n\nAnmerkungen: Anna hat Geburtstag",
        Source::Chat,
    );
    assert_eq!(r.to_read(), Read::default());
    let r = parse("**Beschlüsse**\n\nDer Keller ist voll.", Source::Chat);
    assert_eq!(r.to_read(), Read::default());
    // a list after the empty line is the label's
    let r = parse("Beschlüsse:\n\n- A\n- B", Source::Chat);
    assert_eq!(r.to_read().decisions, ["A", "B"]);
    // and under a heading, what follows it is
    let r = parse("## Beschlüsse\n\nA", Source::Chat);
    assert_eq!(r.to_read().decisions, ["A"]);
}

#[test]
fn an_arrow_or_a_coloured_circle_marks_nothing() {
    // "→" is how people write "so" or "the result"; a red or green circle is a status
    for line in [
        "→ zu teuer, kein Platz im Keller",
        "-> siehe letztes Protokoll",
        "🔴 Heizung im 2. Stock kaputt",
        "🟢 Waschmaschine läuft wieder",
    ] {
        let r = parse(&format!("## Keller\n{line}"), Source::Chat);
        assert_eq!(r.to_read(), Read::default(), "{line:?}");
    }
}

#[test]
fn long_minutes_are_read_in_time() {
    // a 64 KB message of lines that each look like a label, and one of marked items
    let labels: String = (0..2100)
        .map(|i| format!("Something said here {i}: more\n"))
        .collect();
    let marked: String = (0..8000).map(|i| format!("✅ x{i}\n")).collect();
    let nested = "- ".repeat(20_000) + "x";
    let long_line = format!("Beschluss: {}", "wort ".repeat(13_000));
    for text in [&labels, &marked, &nested, &long_line] {
        let start = std::time::Instant::now();
        for source in [Source::Chat, Source::Wiki] {
            parse(text, source);
        }
        // 10 s where an idle machine takes under 2 s: the release gate runs this test beside the
        // other bots' image builds, and 3 s was too little there (3.8 s on 2026-12-09)
        assert!(
            start.elapsed() < std::time::Duration::from_secs(10),
            "{:?} for {} bytes",
            start.elapsed(),
            text.len()
        );
    }
}

#[test]
fn odd_text_is_read_without_panic_and_crlf_like_lf() {
    for text in [
        "",
        "#",
        "# ",
        "\r\n",
        "\\",
        "✅",
        "✅\u{fe0f}",
        "- [ ]",
        "- [x]",
        "TOP",
        "TOP ",
        "1)",
        "**",
        "****",
        ":",
        "a:",
        "\u{feff}",
        "\u{200b}✅ x",
        "## TOP \u{212a}:",
        "Next plenum:",
        "- - - - - x",
        "ẞ: ✅ x",
        "İİİİİİİİ: x",
    ] {
        for source in [Source::Chat, Source::Wiki] {
            parse(text, source);
            marked_line(text);
            is_title(text);
        }
    }
    let lf = format!("{FULL}\n{BOLD_DE}");
    let crlf = lf.replace('\n', "\r\n");
    assert_eq!(parse(&crlf, Source::Chat), parse(&lf, Source::Chat));
}

#[test]
fn a_ticked_box_as_the_bot_writes_it_is_done_not_a_decision() {
    // the page posted as a message has its checkboxes as "☐" and "☑" (protocol.rs)
    let r = parse(
        "## Bins\n- ☑ Ben: order them\n- ☐ Cara: pay\n☒ Dan: ask",
        Source::Chat,
    );
    let read = r.to_read();
    assert!(read.decisions.is_empty(), "{read:?}");
    assert_eq!(read.done, ["Ben: order them", "Dan: ask"]);
    assert_eq!(read.tasks, ["Cara: pay"]);
    assert_eq!(
        marked_line("☑ Ben: order them"),
        Some((Kind::Done, "Ben: order them".to_owned()))
    );
}

#[test]
fn bold_attendance_is_no_substance() {
    // as without the bold: who was there says nothing of what was decided
    for line in ["Anwesend: Anna, Ben", "**Anwesend: Anna, Ben**"] {
        let r = parse(
            &format!("Minutes 13.12.\n\n{line}\n\n## Bins\n✅ \n"),
            Source::Chat,
        );
        assert_eq!(r.substance, 0, "{line}");
    }
}

/// The lines of `text` that [`people_lines`] takes (no code blocks in these).
fn people_of(text: &str) -> Vec<&str> {
    let lines: Vec<&str> = text.lines().collect();
    let taken = people_lines(&lines, &vec![false; lines.len()]);
    (lines.iter().zip(taken))
        .filter(|(_, t)| *t)
        .map(|(l, _)| l.trim())
        .collect()
}

#[test]
fn who_was_there_and_who_wrote_is_told_from_the_minutes() {
    // one line each, however it is dressed
    for line in [
        "Anwesend: Anna, Ben, Cara",
        "**Anwesend:** Anna, Ben",
        "**Anwesend**: Anna, Ben",
        "- Anwesend (3): Anna, Ben, Cara",
        "👥 Present: all but Dan",
        "Entschuldigt: Dan",
        "Nicht anwesend: Dan",
        "Moderation: Anna",
        "Protokollant: Ben",
        "Minutes by: Ben",
        "## Anwesend: Anna",
    ] {
        assert_eq!(people_of(line), [line], "{line}");
    }
    // not these: a sentence, another label, a label that only starts so, and what says
    // when and where
    for line in [
        "Anwesend waren Anna und Ben, Cara kam später.",
        "Anwesenheitsliste hängt im Flur: bitte eintragen",
        "Protokoll: wir haben über den Keller gesprochen",
        "Datum: 15.11.",
        "Ort: Gemeinschaftsraum",
        "Präsentation: Ben zeigt die Pläne",
        "Beschluss: Anwesend sein ist Pflicht",
        "Anwesend ab 19:30: Dan",
    ] {
        assert!(people_of(line).is_empty(), "{line}");
    }
    // each of these labels is one the reader knows as not to be read
    for label in PEOPLE {
        assert_eq!(section_of(label), Some(Section::Admin), "{label}");
    }
}

#[test]
fn a_label_of_people_alone_takes_only_the_names_below_it() {
    // a list right below it, after an empty line too
    let text =
        "Anwesend:\n- Anna\n- Ben (bis 20 Uhr)\n\nKeller: zu voll\nBeschluss: wir räumen auf";
    assert_eq!(
        people_of(text),
        ["Anwesend:", "- Anna", "- Ben (bis 20 Uhr)"]
    );
    let text = "## Anwesend\n\n* Anna\n* Ben\n\n## Keller\n\nzu voll";
    assert_eq!(people_of(text), ["## Anwesend", "* Anna", "* Ben"]);
    // one line of names right below it; the minutes that go on without an empty line stay
    let text = "Anwesend:\nAnna, Ben, Cara\nDer Keller ist zu voll\nWir räumen auf";
    assert_eq!(people_of(text), ["Anwesend:", "Anna, Ben, Cara"]);
    let text = "**Anwesend**\nalle\n\nDer Keller ist zu voll";
    assert_eq!(people_of(text), ["**Anwesend**", "alle"]);
    // below a heading, after the empty line a heading has
    let text = "# Present\n\nAnna, Ben\n\nThe basement is full.";
    assert_eq!(people_of(text), ["# Present", "Anna, Ben"]);
    // a label left empty: what follows is the minutes
    for text in [
        "Anwesend:\n\nDer Keller ist zu voll",
        "Anwesend:\nKeller: zu voll",
        "Anwesend:\n**Keller**\nzu voll",
        "Anwesend:\n## Keller\nzu voll",
        "Anwesend:\nBeschluss: wir räumen auf",
        "Anwesend:\n✅ wir räumen auf",
        "Anwesend:\n- [ ] Ben räumt auf",
        "Present:\nFacilitation:\nMinutes by:\n\nBasement\n- it is full",
    ] {
        let taken = people_of(text);
        assert!(
            taken.iter().all(|l| people_label(l).is_some()),
            "{text:?}: {taken:?}"
        );
    }
    // a label that is a list item takes the items indented below it, not its neighbours
    let text = "- Anwesend:\n  - Anna\n  - Ben\n- Keller\n  - zu voll";
    assert_eq!(people_of(text), ["- Anwesend:", "- Anna", "- Ben"]);
    let text = "- Anwesend:\n- Keller ist voll\n- Hof ist leer";
    assert_eq!(people_of(text), ["- Anwesend:"]);
    // a list that goes on into the minutes is taken to its first line that is no name
    let text = "Anwesend:\n- Anna\n- Keller: zu voll\n- Ben";
    assert_eq!(people_of(text), ["Anwesend:", "- Anna"]);
    // a code block is the code's
    let lines = ["```", "Anwesend: Anna", "```", "Anwesend: Ben"];
    assert_eq!(
        people_lines(&lines, &[true, true, true, false]),
        [false, false, false, true]
    );
}

/// What `text` (chat minutes under one topic) gives the plenum's lists.
fn lists(text: &str) -> Read {
    parse(&format!("## Keller\n{text}"), Source::Chat).to_read()
}

#[test]
fn a_decision_is_read_however_it_is_written() {
    let want = ["Keller: wir streichen ihn weiß"];
    for line in [
        "Beschluss: wir streichen ihn weiß",
        "BESCHLUSS: wir streichen ihn weiß",
        "**Beschluss:** wir streichen ihn weiß",
        "- Beschluss: wir streichen ihn weiß",
        "Beschluss 1: wir streichen ihn weiß",
        "Beschluss (einstimmig): wir streichen ihn weiß",
        "[Beschluss] wir streichen ihn weiß",
        "Beschlossen: wir streichen ihn weiß",
        "Vereinbart: wir streichen ihn weiß",
        "Abgemacht: wir streichen ihn weiß",
        "Wir haben uns geeinigt: wir streichen ihn weiß",
        "Mehrheitsbeschluss: wir streichen ihn weiß",
        "Antrag angenommen: wir streichen ihn weiß",
        "Entscheidung: wir streichen ihn weiß",
        "Einstimmig beschlossen: wir streichen ihn weiß",
        "Wir haben beschlossen: wir streichen ihn weiß",
        "Konsens: wir streichen ihn weiß",
        "Angenommen: wir streichen ihn weiß",
        "Decision: wir streichen ihn weiß",
        "Decided: wir streichen ihn weiß",
        "Approved: wir streichen ihn weiß",
        "Agreed: wir streichen ihn weiß",
        "We have decided: wir streichen ihn weiß",
        "It was agreed: wir streichen ihn weiß",
        "Unanimous: wir streichen ihn weiß",
        "Motion passed: wir streichen ihn weiß",
        "[Decision] wir streichen ihn weiß",
        "✅ wir streichen ihn weiß",
        "✅ Approved: wir streichen ihn weiß",
        "✅ Beschluss: wir streichen ihn weiß",
        "✔️ wir streichen ihn weiß",
        "👍 wir streichen ihn weiß",
        "Ergebnis: Beschluss: wir streichen ihn weiß",
        "Outcome: ✅ wir streichen ihn weiß",
        "Beschluss:\n- wir streichen ihn weiß",
        "**Beschlüsse**\n- wir streichen ihn weiß",
        "Beschlüsse\n- wir streichen ihn weiß",
        "### Decisions\n- wir streichen ihn weiß",
    ] {
        let read = lists(line);
        let got: Vec<&str> = read.decisions.iter().map(String::as_str).collect();
        // (a list under a label is about the whole meeting: no topic in front)
        let plain = ["wir streichen ihn weiß"];
        assert!(got == want || got == plain, "{line:?}: {read:?}");
        assert!(
            read.tasks.is_empty() && read.postponed.is_empty(),
            "{line:?}: {read:?}"
        );
    }
    // a rejection and a compromise are decisions too, marked as what they are
    for (line, mark) in [
        ("❌ wir streichen ihn weiß", "❌"),
        ("👎 wir streichen ihn weiß", "❌"),
        ("Abgelehnt: wir streichen ihn weiß", "❌"),
        ("Rejected: wir streichen ihn weiß", "❌"),
        ("Antrag abgelehnt: wir streichen ihn weiß", "❌"),
        ("Declined: wir streichen ihn weiß", "❌"),
        ("Compromise: wir streichen ihn weiß", "🤝"),
        ("🤝 wir streichen ihn weiß", "🤝"),
        ("Kompromiss: wir streichen ihn weiß", "🤝"),
    ] {
        assert_eq!(
            lists(line).decisions,
            [format!("{mark} Keller: wir streichen ihn weiß")],
            "{line:?}"
        );
    }
}

#[test]
fn a_task_is_read_however_it_is_written() {
    for line in [
        "Aufgabe: Ben fragt den Hausmeister",
        "Aufgaben:\n- Ben fragt den Hausmeister",
        "Aufgaben\n- Ben fragt den Hausmeister",
        "**To-Dos**\n- Ben fragt den Hausmeister",
        "ToDo: Ben fragt den Hausmeister",
        "To-Do: Ben fragt den Hausmeister",
        "To do: Ben fragt den Hausmeister",
        "TODO Ben fragt den Hausmeister",
        "[ToDo] Ben fragt den Hausmeister",
        "[Aufgabe] Ben fragt den Hausmeister",
        "Task: Ben fragt den Hausmeister",
        "Next step: Ben fragt den Hausmeister",
        "Next steps:\n- Ben fragt den Hausmeister",
        "Nächste Schritte:\n- Ben fragt den Hausmeister",
        "**Next steps**\n- Ben fragt den Hausmeister",
        "Zu erledigen: Ben fragt den Hausmeister",
        "Wer macht was:\n- Ben fragt den Hausmeister",
        "Who does what:\n- Ben fragt den Hausmeister",
        "Offene Aufgaben\n- Ben fragt den Hausmeister",
        "Action points\n- Ben fragt den Hausmeister",
        "Action: Ben fragt den Hausmeister",
        "Action item: Ben fragt den Hausmeister",
        "Nächster Schritt: Ben fragt den Hausmeister",
        "Arbeitsauftrag: Ben fragt den Hausmeister",
        "➡️ Ben fragt den Hausmeister",
        "➡️ ToDo: Ben fragt den Hausmeister",
        "👉 Ben fragt den Hausmeister",
        "📌 Ben fragt den Hausmeister",
        "📌 Action: Ben fragt den Hausmeister",
        "- [ ] Ben fragt den Hausmeister",
        "☐ Ben fragt den Hausmeister",
        "Ergebnis: ➡️ Ben fragt den Hausmeister",
    ] {
        let read = lists(line);
        assert_eq!(read.tasks, ["Ben fragt den Hausmeister"], "{line:?}");
        assert!(
            read.decisions.is_empty() && read.postponed.is_empty(),
            "{line:?}: {read:?}"
        );
    }
}

#[test]
fn what_is_put_off_is_read_however_it_is_written() {
    for line in [
        "Vertagt: Werkzeugregal",
        "Verschoben: Werkzeugregal",
        "Postponed: Werkzeugregal",
        "Deferred: Werkzeugregal",
        "Zurückgestellt: Werkzeugregal",
        "Aufgeschoben: Werkzeugregal",
        "Nicht besprochen: Werkzeugregal",
        "Not reached: Werkzeugregal",
        "Not discussed: Werkzeugregal",
        "Put off: Werkzeugregal",
        "⏳ Werkzeugregal",
        "⏳ Deferred: Werkzeugregal",
        "[Vertagt] Werkzeugregal",
        "[Postponed] Werkzeugregal",
        "Vertagt:\n- Werkzeugregal",
        "Werkzeugregal: vertagt",
        "Werkzeugregal: verschoben.",
        "Werkzeugregal – vertagt",
        "Werkzeugregal - postponed",
        "Werkzeugregal (vertagt)",
        "Werkzeugregal (postponed)",
        "Werkzeugregal: zurückgestellt",
        "Werkzeugregal: not reached",
    ] {
        let read = lists(line);
        assert_eq!(read.postponed.len(), 1, "{line:?}: {read:?}");
        assert!(
            read.postponed[0].ends_with("Werkzeugregal"),
            "{line:?}: {read:?}"
        );
        assert!(
            read.decisions.is_empty() && read.tasks.is_empty(),
            "{line:?}: {read:?}"
        );
    }
}

#[test]
fn what_nobody_marked_is_still_read_as_nothing() {
    for text in [
        // a proposal, an idea, the state of things: no decision
        "Vorschlag: wir streichen ihn weiß",
        "Idee: wir streichen ihn weiß",
        "Antrag: wir streichen ihn weiß",
        "Stand: Ben hat gefragt",
        "Problem: er ist feucht",
        // a result nobody called a decision
        "Ergebnis: wir streichen ihn weiß",
        "**Outcome**\nwir streichen ihn weiß",
        "Outcome\nwir streichen ihn weiß",
        "Fazit: alle sind dafür",
        // sentences that have the words in them
        "Wir haben lange über den Beschluss vom letzten Mal geredet.",
        "Die Aufgabe der AG ist es, Angebote einzuholen.",
        "Später mehr dazu.",
        "Ben meint, das sei längst beschlossen - Anna nicht.",
        "Anna – Aufgabe unklar",
        "Todo",
        "todo list",
        // a word that is a remark by itself opens no list of what it says
        "Einstimmig\nDer nächste Punkt ist der Garten",
        "Vertagt\nDer nächste Punkt ist der Garten",
        "Erledigt\nBen hat den Schlüssel",
        "Angenommen\nwir hätten mehr Geld",
        // a dash or a bracket after a word that is no label of an item
        "Hinweis des Vermieters – die Heizung wird gewartet",
        "Garten - Beschluss folgt",
        "[Notiz] wir streichen ihn weiß",
        // the agenda's points are titles, whatever they start with
        "Tagesordnung:\n- Beschluss – Kellerfarbe\n- Aufgaben - Verteilung\n- Werkzeugregal (vertagt)",
        // a label and a dash: what a topic is for, a point of an agenda, a question
        "Beschluss – wir streichen ihn weiß",
        "Beschluss - wir streichen ihn weiß",
        "Decision – we paint it white",
        "Entscheidung – ob wir einen Rasenmäher kaufen",
        "1. Begrüßung\n2. Beschluss – Kellerfarbe\n3. Aufgaben – Verteilung",
        "Approved - by the landlord? We don't know yet.",
        "Todo – Ben fragt den Hausmeister",
        "Vertagt – Werkzeugregal",
        // a label in round brackets
        "(Beschluss) wir streichen ihn weiß",
        "(Decision) making is hard, said Ben.",
        "(ToDo) Ben fragt den Hausmeister",
        // words that are said of other things as often
        "Resolved: the heating works again",
        "Accepted: 3 new members",
        "Passed: the hat for the cash box",
        "Adopted: a cat",
        "Verabschiedet: Anna zieht im Januar aus",
        "Entscheid: liegt bei der Hausverwaltung",
        "Follow-up: Ben said it was fine",
        "Follow up: Ben said it was fine",
        "Auftrag: Hausverwaltung hat den Keller geräumt",
        "Aufträge: hat die Hausverwaltung vergeben",
        "Nicht beschlossen: wir streichen ihn weiß",
        // a label that is one only above a list
        "Next steps: see you in January",
        "Nächste Schritte: wir sehen uns im Januar",
        "[Next steps] see you in January",
        // "not now" words are no labels and put nothing off after a topic
        "Später: Kuchen in der Küche",
        "Nächstes Mal: bitte Tassen mitbringen",
        "Next time: bring cups",
        "On hold: the shelf",
        "Delayed: the delivery of the shelf",
        "Noch nicht entschieden: Werkzeugregal",
        "Kosten: noch offen",
        "Kosten: später",
        "Costs: pending",
        "- Werkzeugregal (nächstes Mal)",
        "Werkzeugregal – später",
        // nothing, and why
        "Aufgabe: keine, wir warten auf den Vermieter",
        "Action: none yet, we wait for the landlord",
        "Decision: none, we talk again",
        "Beschlüsse:\n- keine, nur besprochen",
        "Tasks:\n- nothing yet (the offer is missing)",
    ] {
        let read = lists(text);
        assert!(
            read.decisions.is_empty() && read.tasks.is_empty() && read.done.is_empty(),
            "{text:?}: {read:?}"
        );
        assert!(read.postponed.is_empty(), "{text:?}: {read:?}");
    }
}

#[test]
fn every_label_is_in_one_group_and_the_names_of_sections_are_labels() {
    let mut seen: Vec<&str> = Vec::new();
    for (_, labels) in LABELS {
        for l in *labels {
            assert!(!seen.contains(l), "{l} twice");
            seen.push(l);
        }
    }
    for l in ALONE {
        assert!(exact_section(l).is_some(), "{l}");
    }
}

/// "TODO list" is a label (read with a colon), not "TODO" and a task.
#[test]
fn a_todo_list_is_no_task() {
    for text in [
        "TODO list is on the fridge.",
        "Todo list hangs in the kitchen",
    ] {
        let read = lists(text);
        assert!(read.tasks.is_empty(), "{text:?}: {read:?}");
    }
    assert_eq!(
        lists("TODO Ben fragt den Hausmeister").tasks,
        ["Ben fragt den Hausmeister"]
    );
}

/// A topic's result that says only "not now" puts the topic off, in a message as on a page
/// (`page::read`): "Outcome: vertagt", or "Outcome" and below it "Vertagt". The topic is
/// what is put off; a result of that word without a topic is nothing.
#[test]
fn a_result_that_says_only_later_puts_its_topic_off() {
    for text in [
        "Outcome: vertagt",
        "**Outcome**\nVertagt",
        "Ergebnis\nspäter",
        "Ergebnis:\n- next time",
    ] {
        let read = lists(text);
        assert_eq!(read.postponed, ["Keller"], "{text:?}: {read:?}");
        assert!(
            read.decisions.is_empty() && read.tasks.is_empty(),
            "{text:?}"
        );
    }
    assert!(parse("Outcome: vertagt", Source::Chat)
        .to_read()
        .postponed
        .is_empty());
    // the chat template filled in that way
    let filled = "# Minutes House plenum 15 November 2026\n\n## 1. Keller\n\n**Background**\n\nzu voll\n\n**Outcome**\nVertagt\n\n## 2. Garten\n\n**Background**\n\n**Outcome**\n\n✅ Approved: wir pflanzen Tomaten";
    let read = parse(filled, Source::Chat).to_read();
    assert_eq!(read.postponed, ["Keller"], "{read:?}");
    assert_eq!(read.decisions, ["Garten: wir pflanzen Tomaten"], "{read:?}");
}

/// The chat template writes the page's topics as numbered headings ("## 2. Aufgaben"): one
/// named like a label is a topic, and the text below it is no task or decision.
#[test]
fn a_numbered_heading_is_a_topic_whatever_its_title() {
    let text = "# Minutes House plenum\n\n## 1. Aufgaben\nWir müssen sie neu verteilen, keiner hat Lust.\n\n## 2. Entscheidung\nWir reden nächstes Mal weiter.\n➡️ Ben fragt den Hausmeister\n\n**3. Beschlüsse**\nAlle vom letzten Mal stehen online.";
    let r = parse(text, Source::Chat);
    assert_eq!(r.topics, ["Aufgaben", "Entscheidung", "Beschlüsse"]);
    let read = r.to_read();
    assert!(read.decisions.is_empty(), "{read:?}");
    assert_eq!(read.tasks, ["Ben fragt den Hausmeister"]);
    assert_eq!(
        items(&r, Kind::Task),
        pairs(&[("Entscheidung", "Ben fragt den Hausmeister")])
    );
    // unnumbered, or with the number after it, a heading is still a label
    assert_eq!(
        lists("### Decision 2\n- wir streichen ihn").decisions,
        ["wir streichen ihn"]
    );
    assert_eq!(
        lists("## Beschlüsse\n- wir streichen ihn").decisions,
        ["wir streichen ihn"]
    );
}

/// Who led and who wrote, named by one label of two ("Moderation & Protokoll: Anna"), is
/// on no page either; a bare "Protokoll" beside another word is not.
#[test]
fn a_label_of_people_joined_from_two_is_one_too() {
    for line in [
        "Moderation & Protokoll: Anna",
        "Moderation/Protokoll: Anna/Ben",
        "**Moderation und Protokoll:** Anna",
        "Facilitation and minutes: Ben",
        "Anwesend/Entschuldigt: alle/Dan",
    ] {
        assert_eq!(people_of(line), [line], "{line}");
    }
    for line in [
        "Protokoll & Beschlüsse: siehe unten",
        "Keller/Protokoll: wird nachgereicht",
        "Moderation des Treffens mit der Hausverwaltung: Anna fragt nach",
    ] {
        assert!(people_of(line).is_empty(), "{line}");
    }
}

/// A decision whose text says "not now" decides nothing: it puts off the topic it stands
/// under, in German and in English, by a label and by a marker. Without a topic there is
/// nothing to put off.
#[test]
fn a_decision_that_says_not_now_puts_its_topic_off() {
    for line in [
        "Beschluss: vertagt",
        "Beschluss: Vertagt.",
        "Beschluss: vertagt auf Januar",
        "Beschluss: verschoben, zu wenige da",
        "Entscheidung: nächstes Mal",
        "Entscheidung: nächstes Mal, wenn mehr Leute da sind",
        "Entscheidung: später",
        "Entscheidung: noch offen",
        "Beschluss: steht noch aus",
        "Decision: postponed",
        "Decision: postponed until spring",
        "Decision: deferred to the next plenum",
        "Decision: next time",
        "Decision: later, when more of us are here",
        "Decision: pending",
        "Decision: not yet",
        "Approved: postponed",
        "✅ vertagt",
        "✅ Beschluss: vertagt auf Januar",
        "Ergebnis: Beschluss: vertagt",
        "Outcome: ✅ postponed until spring",
        "Beschlüsse:\n- vertagt",
    ] {
        let read = lists(line);
        assert_eq!(read.postponed, ["Keller"], "{line:?}: {read:?}");
        assert!(
            read.decisions.is_empty() && read.tasks.is_empty(),
            "{line:?}: {read:?}"
        );
        // (the page's line reader says the same)
        if !line.contains('\n') {
            assert_eq!(
                line_item(line).map(|(kind, _)| kind),
                Some(Kind::Deferred),
                "{line:?}"
            );
        }
        let alone = parse(line, Source::Chat).to_read();
        assert_eq!(alone, Default::default(), "{line:?}: {alone:?}");
    }
    // a decision that has these words in it, or begins with one and goes on as a sentence
    for line in [
        "Beschluss: Nächstes Mal bringt jeder eine Tasse mit",
        "Beschluss: Später kaufen wir ein zweites",
        "Beschluss: Verschoben wird der Putztag, nicht das Plenum",
        "Decision: Next time everybody brings a cup",
        "Decision: Later meetings start at 19:00",
        "Decision: postponed meetings are announced in the room",
        "✅ Offen bleibt die Tür nur im Sommer",
    ] {
        let read = lists(line);
        assert_eq!(read.decisions.len(), 1, "{line:?}: {read:?}");
        assert!(read.postponed.is_empty(), "{line:?}: {read:?}");
    }
}

/// A result that begins with a word of postponement and says why or until when puts its
/// topic off, as one that is only that word does.
#[test]
fn a_result_that_says_later_and_why_puts_its_topic_off() {
    for text in [
        "Ergebnis: vertagt, zu wenige da",
        "Ergebnis: Vertagt auf Januar",
        "Ergebnis: verschoben wegen Zeit",
        "Ergebnis: nicht besprochen, keine Zeit",
        "**Ergebnis**\nVertagt auf das nächste Plenum",
        "Ergebnis: später, wenn mehr da sind",
        "Ergebnis: nächstes Plenum",
        "Ergebnis: keine Zeit mehr",
        "Outcome: postponed until spring",
        "Outcome: deferred to the next plenum",
        "Outcome: not reached - no time",
        "**Outcome**\nPostponed, too few of us",
        "Outcome: next time (Anna is away)",
        "Outcome: ran out of time",
        "Outcome: tbd",
    ] {
        let read = lists(text);
        assert_eq!(read.postponed, ["Keller"], "{text:?}: {read:?}");
        assert!(
            read.decisions.is_empty() && read.tasks.is_empty(),
            "{text:?}"
        );
    }
    // a result that only begins like it
    for text in [
        "Ergebnis: Verschoben wurde nur das Regal, der Rest bleibt",
        "Ergebnis: Später Nachmittag passt allen",
        "Outcome: Postponed meetings are announced in the room",
        "Outcome: Next time everybody brings a cup",
    ] {
        let read = lists(text);
        assert!(read.postponed.is_empty(), "{text:?}: {read:?}");
    }
}

/// A list under a label that stands in what a topic is about (below "Background",
/// "Hintergrund", "Kontext" …, up to the result's label) is a part of that: no decision and
/// no task of this meeting. Below the result's label, and where there is no such label at
/// all, it is what its label says.
#[test]
fn a_list_under_a_label_in_the_background_is_no_decision_and_no_task() {
    for (about, outcome) in [
        ("**Background**", "**Outcome**"),
        ("**Hintergrund**", "**Ergebnis**"),
        ("Hintergrund:", "Ergebnis:"),
        ("Kontext", "Fazit"),
        ("**Ausgangslage**", "**Resultat**"),
        ("Background", "Outcome"),
    ] {
        let text = format!(
            "## Keller\n{about}\nWas bisher war.\nEntscheidungen\n- 2019: er wird Lager\n- 2021: er bleibt Lager\nAufgaben:\n- Ben wollte fragen\n**Tasks**\n- Cara wanted to ask\n\n{outcome}\nBeschlüsse:\n- wir räumen ihn aus\n\nAufgaben\n- Dan bestellt den Container"
        );
        let read = parse(&text, Source::Chat).to_read();
        assert_eq!(read.decisions, ["wir räumen ihn aus"], "{about}: {read:?}");
        assert_eq!(
            read.tasks,
            ["Dan bestellt den Container"],
            "{about}: {read:?}"
        );
    }
    // a line that says itself what it is counts wherever it stands
    let text =
        "## Keller\n**Hintergrund**\n✅ wir räumen ihn aus\nAufgabe: Dan bestellt den Container";
    let read = parse(text, Source::Chat).to_read();
    assert_eq!(read.decisions, ["Keller: wir räumen ihn aus"]);
    assert_eq!(read.tasks, ["Dan bestellt den Container"]);
    // the next topic, a heading and another label end what the topic is about
    for text in [
        "## Keller\n**Hintergrund**\nzu voll\n## Garten\nBeschlüsse:\n- wir räumen ihn aus",
        "## Keller\n**Hintergrund**\nzu voll\n### Beschlüsse\n- wir räumen ihn aus",
        "## Keller\n**Hintergrund**\nzu voll\n**Diskussion**\nlang\n**Beschlüsse**\n- wir räumen ihn aus",
        // minutes without any such label: the classic lists
        "Beschlüsse:\n- wir räumen ihn aus",
        "Diskussion:\nlang\n\nBeschlüsse\n- wir räumen ihn aus",
    ] {
        let read = parse(text, Source::Chat).to_read();
        assert_eq!(read.decisions, ["wir räumen ihn aus"], "{text:?}: {read:?}");
    }
}

/// A topic written with its number on a plain line is a topic, in German and in English.
#[test]
fn a_numbered_line_is_a_topic() {
    let text = "Protokoll Hausplenum\n\nTOP 1: Heizung\n✅ wir entlüften sie\n\nTOP 2 – Garten\nBeschluss: wir pflanzen Tomaten\n\nPunkt 3) Flur\n➡️ Ben fegt\n\nItem 4: Bins\nDecision: we buy one\n\nTOP 5 Keller\nErgebnis: vertagt";
    let r = parse(text, Source::Chat);
    assert_eq!(r.topics, ["Heizung", "Garten", "Flur", "Bins", "Keller"]);
    let read = r.to_read();
    assert_eq!(
        read.decisions,
        [
            "Heizung: wir entlüften sie",
            "Garten: wir pflanzen Tomaten",
            "Bins: we buy one"
        ]
    );
    assert_eq!(read.postponed, ["Keller"]);
    // a sentence that begins like one
    for text in [
        "Item 3 is done, said Ben.",
        "Punkt 1 der Hausordnung gilt weiter.",
        "Top 10 der Ausreden hängt am Kühlschrank.",
        "Thema 2024 war der Garten.",
    ] {
        assert!(parse(text, Source::Chat).topics.is_empty(), "{text:?}");
    }
}

/// Each word has its counterpart in the other language: what is read in German is read in
/// English and the other way round.
#[test]
fn german_and_english_words_are_read_alike() {
    for (german, english) in [
        ("Beschluss", "Decision"),
        ("Beschlossen", "Decided"),
        ("Entscheidung", "Resolution"),
        ("Einigung", "Agreement"),
        ("Geeinigt", "Agreed"),
        ("Genehmigt", "Approved"),
        ("Konsens", "Consensus"),
        ("Einstimmig", "Unanimous"),
        ("Einstimmig beschlossen", "Unanimously approved"),
        ("Mehrheitsbeschluss", "Majority decision"),
        ("Wir haben beschlossen", "We decided"),
        ("Es wurde beschlossen", "It was decided"),
        ("Beschluss gefasst", "Decision made"),
        ("Antrag angenommen", "Motion passed"),
        ("Vorschlag angenommen", "Proposal accepted"),
        ("Abgelehnt", "Rejected"),
        ("Nicht angenommen", "Not approved"),
        ("Antrag abgelehnt", "Motion rejected"),
        ("Dagegen entschieden", "Decided against"),
        ("Kompromiss", "Compromise"),
        ("Aufgabe", "Task"),
        ("Zu tun", "To do"),
        ("Arbeitsauftrag", "Assignment"),
        ("Wir beschließen", "We decide"),
        ("Mehrheitlich beschlossen", "Decided by majority"),
        ("Vertagung", "Postponement"),
        ("Aktionspunkt", "Action point"),
        ("Nächster Schritt", "Next step"),
        ("Vertagt", "Postponed"),
        ("Verschoben", "Deferred"),
        ("Zurückgestellt", "Put off"),
        ("Nicht geschafft", "Not reached"),
        ("Nicht besprochen", "Not discussed"),
        ("Erledigt", "Done"),
        ("Abgeschlossen", "Completed"),
    ] {
        let (de, en) = (
            lists(&format!("{german}: das Ding")),
            lists(&format!("{english}: das Ding")),
        );
        assert_eq!(de, en, "{german} / {english}");
        let said = de.decisions.len() + de.tasks.len() + de.postponed.len() + de.done.len();
        assert_eq!(said, 1, "{german}: {de:?}");
        // above a list
        let (de, en) = (
            lists(&format!("**{german}**\n- das Ding")),
            lists(&format!("**{english}**\n- das Ding")),
        );
        assert_eq!(de, en, "{german} / {english} above a list");
        let said = de.decisions.len() + de.tasks.len() + de.postponed.len() + de.done.len();
        assert_eq!(said, 1, "{german} above a list: {de:?}");
    }
    // the names of sections alone, above a list
    for (german, english) in [("Arbeitsaufträge", "Assignments"), ("Aufgaben", "Tasks")] {
        let (de, en) = (
            lists(&format!("{german}\n- das Ding")),
            lists(&format!("{english}\n- das Ding")),
        );
        assert_eq!(de, en, "{german} / {english} alone");
        assert_eq!(de.tasks, ["das Ding"], "{german} alone");
    }
    // the labels of a topic's parts
    for (german, english) in [
        ("Hintergrund", "Background"),
        ("Kontext", "Context"),
        ("Ergebnis", "Outcome"),
        ("Ergebnis", "Result"),
        ("Fazit", "Conclusion"),
    ] {
        for form in ["**{}**", "{}:", "{}", "#### {}"] {
            let (de, en) = (form.replace("{}", german), form.replace("{}", english));
            assert_eq!(heads(&de), heads(&en), "{de} / {en}");
            assert!(heads(&de).is_some(), "{de}");
        }
    }
    // "not now" as all a result says
    for (german, english) in [
        ("später", "later"),
        ("nächstes Mal", "next time"),
        ("nächstes Plenum", "next plenum"),
        ("noch nicht entschieden", "not yet decided"),
        ("noch offen", "still open"),
        ("steht noch aus", "pending"),
        ("keine Zeit mehr", "no time left"),
        ("wird fortgesetzt", "to be continued"),
        ("übersprungen", "skipped"),
    ] {
        for word in [german, english] {
            assert!(only_postpones(word), "{word}");
            let read = lists(&format!("Ergebnis: {word}"));
            assert_eq!(read.postponed, ["Keller"], "{word}: {read:?}");
        }
    }
}

/// Minutes written in German in the shape of the template read as their English twin does.
#[test]
fn minutes_in_german_read_as_their_english_twin() {
    let german = "# Protokoll Hausplenum 15. November 2026\n\n## 1. Tonnen\n\n**Hintergrund**\n\nDie gelbe ist donnerstags voll.\n\n**Ergebnis**\n\n✅ Beschlossen: wir kaufen eine zweite\n➡️ Aufgabe: Ben bestellt sie\n\n## 2. Fest\n\n**Hintergrund**\n\nWer organisiert es?\n\n**Ergebnis**\n\nVertagt auf das Frühjahr\n\n## 3. Keller\n\n**Hintergrund**\n\n**Ergebnis**\n\n**Beschlüsse**\n- wir räumen ihn aus\n\n**Aufgaben**\n- Cara bestellt den Container\n\n## 4. Flur\n\n**Hintergrund**\n\n**Ergebnis**\n\nBeschluss: vertagt\n\n## Nächstes Plenum – Tagesordnung\n- Garten\n\n## Erledigt\n- [x] Dan hat den Schlüssel kopiert";
    let english = "# Minutes House plenum 15 November 2026\n\n## 1. Tonnen\n\n**Background**\n\nDie gelbe ist donnerstags voll.\n\n**Outcome**\n\n✅ Approved: wir kaufen eine zweite\n➡️ ToDo: Ben bestellt sie\n\n## 2. Fest\n\n**Background**\n\nWer organisiert es?\n\n**Outcome**\n\nPostponed until spring\n\n## 3. Keller\n\n**Background**\n\n**Outcome**\n\n**Decisions**\n- wir räumen ihn aus\n\n**Tasks**\n- Cara bestellt den Container\n\n## 4. Flur\n\n**Background**\n\n**Outcome**\n\nDecision: postponed\n\n## Next Plenum – Agenda\n- Garten\n\n## Done\n- [x] Dan hat den Schlüssel kopiert";
    let (de, en) = (parse(german, Source::Chat), parse(english, Source::Chat));
    assert_eq!(de.topics, ["Tonnen", "Fest", "Keller", "Flur"]);
    assert_eq!(de.topics, en.topics);
    assert_eq!(de.next, ["Garten"]);
    assert_eq!(de.next, en.next);
    let read = de.to_read();
    assert_eq!(read, en.to_read());
    assert_eq!(
        read.decisions,
        // (a point of a list under a label has no topic in front)
        ["Tonnen: wir kaufen eine zweite", "wir räumen ihn aus"]
    );
    assert_eq!(
        read.tasks,
        ["Ben bestellt sie", "Cara bestellt den Container"]
    );
    // (what is on the next plenum's agenda is put off too)
    assert_eq!(read.postponed, ["Fest", "Flur", "Garten"]);
    assert_eq!(read.done, ["Dan hat den Schlüssel kopiert"]);
    // the result after an empty line, as the template is filled in
    for text in [
        "## Keller\n\n**Ergebnis**\n\nWir haben lange geredet.",
        "## Keller\n\n**Outcome**\n\nWir haben lange geredet.",
    ] {
        let r = parse(text, Source::Chat);
        let results: Vec<&str> = (r.items.iter())
            .filter(|i| i.kind == Kind::Result)
            .map(|i| i.text.as_str())
            .collect();
        assert_eq!(results, ["Wir haben lange geredet."], "{text:?}");
    }
    // not for a label of items: the minutes go on after an empty "Tasks:"
    let read = parse(
        "## Keller\n\nAufgaben:\n\nWir haben lange geredet.",
        Source::Chat,
    )
    .to_read();
    assert_eq!(read, Default::default());
}

/// Who was there, who led and who wrote, in more words of both languages; a word that is as
/// often a topic ("Gäste", "Leitung") is none of them, as its line would be left off the page.
#[test]
fn more_labels_of_people_in_german_and_english() {
    // ("Es fehlen:" lists what is missing as often: "Es fehlen: zwei Leitern"; §20)
    let text = "Protokoll\nAnwesend sind: Anna, Ben\nProtokollführung: Dan\nGesprächsleitung: Eve\nModeriert von: Eve\nAttending: Anna, Ben\nApologies: Cara\nNotes by: Dan\nFacilitated by: Eve\nEs fehlen: zwei Leitern\nGäste: dürfen drei Nächte bleiben\nLeitung: tropft im Keller\nGuests: up to three nights";
    let lines: Vec<&str> = text.lines().collect();
    let got = people_lines(&lines, &vec![false; lines.len()]);
    let left_out: Vec<&str> = (lines.iter().zip(&got))
        .filter(|(_, out)| **out)
        .map(|(l, _)| *l)
        .collect();
    assert_eq!(left_out, lines[1..9]);
}

/// A postponement under a topic that names only the day it goes to ("Vertagt: auf Januar",
/// "⏳ 22.11.") puts that topic off, as the page reads the same line (`page::postpones`);
/// with chat minutes only what they put off comes onto the next page, so the topic was lost.
/// A point of the template's "Postponed:" after all topics that is only a day is nothing.
#[test]
fn a_postponement_that_names_only_a_day_puts_its_topic_off() {
    for line in [
        "Vertagt: auf Januar",
        "Postponed: to January",
        "⏳ 22.11.",
        "⏳ auf Januar",
        "Verschoben: auf Sonntag",
    ] {
        let read = lists(line);
        assert_eq!(read.postponed, ["Keller"], "{line:?}: {read:?}");
        assert!(read.decisions.is_empty(), "{line:?}");
        let alone = parse(line, Source::Chat).to_read();
        assert!(alone.postponed.is_empty(), "{line:?}: {alone:?}");
    }
    let template = "## Keller\nzu voll\n\nPostponed:\n- 22.11.";
    assert!(parse(template, Source::Chat).to_read().postponed.is_empty());
}

/// The result on its label's line ("Ergebnis: lange geredet") ends what the topic is about,
/// as on a page (`page::Sections`): a list under a label below it is what the label says.
#[test]
fn a_result_on_its_labels_line_ends_the_background() {
    for (about, result) in [
        ("**Hintergrund**", "Ergebnis: lange geredet"),
        ("**Background**", "Outcome: we talked for long"),
        ("Kontext", "Fazit: alle sind dafür"),
    ] {
        let text =
            format!("## Keller\n{about}\nzu voll\n{result}\nBeschlüsse:\n- wir räumen ihn aus");
        let read = parse(&text, Source::Chat).to_read();
        assert_eq!(read.decisions, ["wir räumen ihn aus"], "{text:?}: {read:?}");
    }
}

/// "Es fehlen:" lists what is missing as often as who is: its lines stay on the page.
#[test]
fn what_is_missing_is_no_attendance() {
    for text in [
        "## Werkstatt\nEs fehlen:\n- Schraubenzieher\n- Leiter",
        "Es fehlen: zwei Stühle für das Fest",
        "**Es fehlen**\nnoch 200 € für die Reparatur",
    ] {
        assert!(people_of(text).is_empty(), "{text:?}");
    }
}

/// A label that is one only above a list ("Next steps", "Nächste Schritte") is none with a
/// typo and text after it either.
#[test]
fn a_label_only_above_a_list_is_none_with_a_typo_either() {
    for text in [
        "Nächste Schrite: wir sehen uns im Januar",
        "Next stpes: see you in January",
    ] {
        assert_eq!(lists(text), Default::default(), "{text:?}");
    }
    assert_eq!(
        lists("Nächste Schrite:\n- Ben fragt den Hausmeister").tasks,
        ["Ben fragt den Hausmeister"]
    );
}

/// An umlaut or ß written as two letters ("naechstes", "beschliessen", "Arbeitsauftraege"),
/// or as a letter and a combining mark, reads as the word does: every list of words is
/// compared so, not only the words the lists happen to have in both spellings.
#[test]
fn umlauts_written_as_two_letters_read_alike() {
    for (with, without) in [
        (
            "Arbeitsaufträge:\n- Ben fragt",
            "Arbeitsauftraege:\n- Ben fragt",
        ),
        ("Zurückgewiesen: der Antrag", "Zurueckgewiesen: der Antrag"),
        ("Ergebnis: übersprungen", "Ergebnis: uebersprungen"),
        (
            "Ergebnis: beim nächsten Mal",
            "Ergebnis: beim naechsten Mal",
        ),
        (
            "Ergebnis: auf nächstes Plenum vertagt",
            "Ergebnis: auf naechstes Plenum vertagt",
        ),
        (
            "Ergebnis: auf nächstes Mal vertagt",
            "Ergebnis: auf na\u{308}chstes Mal vertagt",
        ),
        ("Klärungsbedarf: wer zahlt", "Klaerungsbedarf: wer zahlt"),
    ] {
        let kinds = |text: &str| -> Vec<Kind> {
            let r = parse(&format!("## Keller\n{text}"), Source::Chat);
            r.items.iter().map(|i| i.kind).collect()
        };
        assert_eq!(lists(with), lists(without), "{with:?} / {without:?}");
        assert_eq!(kinds(with), kinds(without), "{with:?} / {without:?}");
        assert!(!kinds(with).is_empty(), "{with:?}");
    }
    for (with, without) in [
        ("Protokollführer: Dan", "Protokollfuehrer: Dan"),
        ("Gesprächsleitung: Eve", "Gespraechsleitung: Eve"),
    ] {
        assert_eq!(people_of(with), [with]);
        assert_eq!(people_of(without), [without]);
    }
}

/// A topic put off once more ("erneut vertagt", "postponed again") is put off, and so is one
/// whose result says "not now" in a word that had no counterpart in the other language
/// ("noch keine Entscheidung" / "no decision yet", "zu besprechen" / "to be discussed", "on
/// hold" / "pausiert" …). Otherwise the topic read as discussed and was lost.
#[test]
fn postponed_once_more_and_in_the_missing_counterparts_puts_off() {
    for (german, english) in [
        ("erneut vertagt", "postponed again"),
        ("wieder vertagt", "once again postponed"),
        ("nochmal verschoben", "deferred again"),
        ("erneut vertagt auf Januar", "postponed again until January"),
        ("Vertagt aus Zeitgründen", "postponed as Anna is away"),
        ("noch keine Entscheidung", "no decision yet"),
        ("keine Entscheidung", "no decision"),
        ("zu besprechen", "to be discussed"),
        ("pausiert", "on hold"),
        ("auf Eis gelegt", "on ice"),
        ("nächstes Treffen", "next meeting"),
        ("bleibt offen", "remains open"),
        ("offen geblieben", "left open"),
        ("beim nächsten Plenum", "at the next plenum"),
        ("nicht behandelt", "not dealt with"),
        ("nicht dazu gekommen", "didn't get to it"),
    ] {
        for word in [german, english] {
            assert!(puts_off(word), "{word}");
            let read = lists(&format!("Ergebnis: {word}"));
            assert_eq!(read.postponed, ["Keller"], "{word}: {read:?}");
            let read = lists(&format!("Beschluss: {word}"));
            assert!(read.decisions.is_empty(), "{word}: {read:?}");
        }
    }
    // as a label they say nothing ("Pausiert: der Putzplan" is no postponement)
    for text in ["Pausiert: der Putzplan", "Zu besprechen: der Putzplan"] {
        assert_eq!(lists(text), Default::default(), "{text}");
    }
    // a sentence that begins so is a result, or a decision
    for text in [
        "Ergebnis: Wieder vertagt wird nichts ohne Grund",
        "Ergebnis: Again the postponed meetings are announced",
    ] {
        assert!(lists(text).postponed.is_empty(), "{text}");
    }
}

/// The chat template writes the page's topics as numbered headings; a topic whose title
/// reads like a decision ("Beschluss: Fahrradkeller umbauen?", from a `!top`) is a topic
/// there, no decision, whether or not the template was filled in.
#[test]
fn a_numbered_heading_with_a_label_in_its_title_is_a_topic() {
    let text = "# Minutes House plenum 15 November 2026\n\n## 1. Beschluss: Fahrradkeller umbauen?\n\n**Background**\n\n**Outcome**\n\nWir haben geredet.\n\n## 2. Task: Ben\n\n**Background**\n\n**Outcome**\n";
    let r = parse(text, Source::Chat);
    assert_eq!(r.topics, ["Beschluss: Fahrradkeller umbauen?", "Task: Ben"]);
    assert_eq!(r.to_read(), Default::default());
}

/// A topic may be named like a label of people ("Moderation", "Anwesenheit"): what stands
/// under it stays on the page unless it reads as names and nothing else. (A line taken for
/// attendance is left off the page, so a wrong guess would lose what people wrote.)
#[test]
fn a_topic_named_like_a_label_of_people_keeps_its_text() {
    let left_out = |text: &str| -> Vec<String> {
        let lines: Vec<&str> = text.lines().collect();
        let got = people_lines(&lines, &vec![false; lines.len()]);
        (lines.iter().zip(&got))
            .filter(|(_, out)| **out)
            .map(|(l, _)| (*l).to_owned())
            .collect()
    };
    // what is about the thing, not who did it: every line stays
    for text in [
        "## Moderation\nWir brauchen ab Januar eine neue Regel.",
        "## Moderation\n- Anna macht es im Januar\n- Ben im Februar",
        "**Moderation**\nwechselt ab Januar monatlich",
        "Moderation: wechselt ab Januar monatlich",
        "Moderation:\nnoch offen",
        "## Anwesenheit\nZu wenige kommen zum Plenum.",
        "Anwesenheit: beim Plenum ist sie zu niedrig",
        "## Attendance\nToo few of us come to the plenum.",
        "Facilitation: rotates monthly from January",
        "Protokollführung: wechselt jedes Mal",
        "Apologies: we should send them earlier",
    ] {
        assert_eq!(left_out(text), Vec::<String>::new(), "{text:?}");
    }
    // who was there, who led, who wrote: left out
    for (text, want) in [
        ("## Moderation\nAnna", &["## Moderation", "Anna"][..]),
        (
            "**Anwesend**\nAnna, Ben und Cara",
            &["**Anwesend**", "Anna, Ben und Cara"],
        ),
        (
            "Anwesend:\nanna, ben, cara",
            &["Anwesend:", "anna, ben, cara"],
        ),
        ("Anwesend: alle außer Ben", &["Anwesend: alle außer Ben"]),
        (
            "Anwesend: alle bis auf Ben",
            &["Anwesend: alle bis auf Ben"],
        ),
        ("Present: all but Dan", &["Present: all but Dan"]),
        ("Present: everyone", &["Present: everyone"]),
        (
            "Moderation: Eve (ab 20 Uhr Anna)",
            &["Moderation: Eve (ab 20 Uhr Anna)"],
        ),
        (
            "Attendees:\n- Anna\n- Ben (later)\n- Cara Example",
            &["Attendees:", "- Anna", "- Ben (later)", "- Cara Example"],
        ),
        ("Protokoll von: Dan", &["Protokoll von: Dan"]),
        (
            "Minutes by: @dan:example.org",
            &["Minutes by: @dan:example.org"],
        ),
    ] {
        assert_eq!(left_out(text), want, "{text:?}");
    }
}

/// A decision that begins with "nobody" or "nothing" and goes on as a sentence is one;
/// "none", and why, is nothing.
#[test]
fn a_decision_that_begins_with_nothing_and_goes_on_is_a_decision() {
    for (line, want) in [
        (
            "Beschluss: Niemand, der nicht hier wohnt, bekommt einen Schlüssel.",
            "Keller: Niemand, der nicht hier wohnt, bekommt einen Schlüssel.",
        ),
        (
            "Beschluss: Nichts, was im Flur steht, bleibt dort.",
            "Keller: Nichts, was im Flur steht, bleibt dort.",
        ),
        (
            "Decision: nothing (except bikes) in the hallway",
            "Keller: nothing (except bikes) in the hallway",
        ),
        (
            "Decision: Nobody, except Anna, has a key",
            "Keller: Nobody, except Anna, has a key",
        ),
        (
            "Beschluss: Keine Haustiere im Treppenhaus",
            "Keller: Keine Haustiere im Treppenhaus",
        ),
    ] {
        assert_eq!(lists(line).decisions, [want], "{line:?}");
        assert_eq!(
            line_item(line).map(|(kind, _)| kind),
            Some(Kind::Approved),
            "{line:?}"
        );
    }
    for line in [
        "Beschluss: keine, nur besprochen",
        "Beschluss: nichts (zu teuer)",
        "Beschluss: Nichts (zu teuer).",
        "Decision: none, we talk again",
        "Decision: nothing yet – the offer is missing",
        "Aufgabe: niemand, alle haben keine Zeit",
        "Action: none yet, we wait for the landlord",
    ] {
        let read = lists(line);
        assert!(
            read.decisions.is_empty() && read.tasks.is_empty(),
            "{line:?}: {read:?}"
        );
        assert_eq!(line_item(line), None, "{line:?}");
    }
}

/// "Status", "Stand", "Problem" and the like head a report, not what a topic is about: a
/// list under "Beschlüsse" after them is this meeting's.
#[test]
fn a_report_under_status_does_not_hide_the_decisions_after_it() {
    for label in [
        "Status",
        "Stand",
        "Sachstand",
        "Problem",
        "Situation",
        "Anliegen",
    ] {
        for form in ["{}:", "**{}**"] {
            let label = form.replace("{}", label);
            let text = format!(
                "## Keller\n{label}\n- er ist feucht\n- das Regal schimmelt\n\nBeschlüsse:\n- wir räumen ihn aus\n\nAufgaben:\n- Dan bestellt den Container"
            );
            let read = parse(&text, Source::Chat).to_read();
            assert_eq!(read.decisions, ["wir räumen ihn aus"], "{label}: {read:?}");
            assert_eq!(
                read.tasks,
                ["Dan bestellt den Container"],
                "{label}: {read:?}"
            );
            assert_eq!(heads(&label), Some(Heads::Other), "{label}");
        }
    }
    // the labels of what a topic is about still do
    for label in [
        "Background",
        "Hintergrund",
        "Context",
        "Kontext",
        "Ausgangslage",
        "Beschreibung",
        "Description",
    ] {
        assert_eq!(
            heads(&format!("**{label}**")),
            Some(Heads::Background),
            "{label}"
        );
    }
}

/// "Agenda item 3: Bins" is a topic, as "TOP 3: Tonnen" is.
#[test]
fn an_agenda_item_with_its_number_is_a_topic() {
    let text = "Minutes\n\nAgenda item 1: Bins\nDecision: we buy one\n\nAgenda item 2 – Garden\n➡️ Ben waters it\n\nTagesordnungspunkt 3: Keller\nBeschluss: wir räumen ihn aus";
    let r = parse(text, Source::Chat);
    assert_eq!(r.topics, ["Bins", "Garden", "Keller"]);
    assert_eq!(
        r.to_read().decisions,
        ["Bins: we buy one", "Keller: wir räumen ihn aus"]
    );
    assert!(parse("Agenda items 3 and 4 were skipped.", Source::Chat)
        .topics
        .is_empty());
}

/// People often write down the points first and the minutes below: that list is the agenda,
/// under every name people give it, and never a topic, a decision or a task of its own.
#[test]
fn the_list_of_points_written_first_is_the_agenda() {
    for label in [
        "TOPs:",
        "Tagesordnung:",
        "Tagesordnungspunkte:",
        "Tagesordnungspunkte",
        "Top Punkte:",
        "TOP-Punkte:",
        "Top Punkte",
        "Themen heute:",
        "Heutige Themen",
        "Themen",
        "**Themen heute**",
        "Themenliste:",
        "Agenda:",
        "Agenda items:",
        "Today's topics:",
        "Topics",
    ] {
        let text = format!(
            "Protokoll Hausplenum\n\n{label}\n- Heizung\n- Garten\n- Beschlüsse vom letzten Mal\n- Aufgaben\n\nHeizung:\nBeschluss: wir entlüften sie\n\nGarten:\nAufgabe: Cara gießt"
        );
        let r = parse(&text, Source::Chat);
        assert_eq!(
            r.agenda,
            [
                "Heizung",
                "Garten",
                "Beschlüsse vom letzten Mal",
                "Aufgaben"
            ],
            "{label}"
        );
        assert_eq!(r.topics, ["Heizung", "Garten"], "{label}");
        let read = r.to_read();
        assert_eq!(read.decisions, ["Heizung: wir entlüften sie"], "{label}");
        assert_eq!(read.tasks, ["Cara gießt"], "{label}");
        assert!(read.postponed.is_empty(), "{label}: {read:?}");
    }
    // on one line
    let r = parse(
        "Protokoll\n\nThemen heute: Heizung, Garten, Flur",
        Source::Chat,
    );
    assert_eq!(r.agenda, ["Heizung", "Garten", "Flur"]);
    assert!(r.topics.is_empty());
    // without any label: the points, then the same points with what was said
    let text = "Protokoll Hausplenum\n\n1. Heizung\n2. Garten\n3. Beschluss Kellerfarbe\n4. Aufgaben\n\nTOP 1: Heizung\nBeschluss: wir entlüften sie\n\nTOP 2: Garten\nAufgabe: Cara gießt";
    let r = parse(text, Source::Chat);
    assert_eq!(r.topics, ["Heizung", "Garten"]);
    let read = r.to_read();
    assert_eq!(read.decisions, ["Heizung: wir entlüften sie"]);
    assert_eq!(read.tasks, ["Cara gießt"]);
    // a sentence that begins with such words is none
    for text in [
        "Themen heute waren vor allem die Heizung und der Garten.",
        "Top Punkte gab es diesmal keine.",
    ] {
        let r = parse(text, Source::Chat);
        assert!(
            r.agenda.is_empty() && r.topics.is_empty(),
            "{text:?}: {r:?}"
        );
    }
}

/// Lines people indent below another line are points, however they indented them; code and
/// what is below a list point already are left as they are.
#[test]
fn typed_indentation_is_read_as_points() {
    assert_eq!(
        typed_indents("Top\n    1 Rooms\n        1.1 Leaving\n    2. Dryer\nText"),
        "Top\n- 1 Rooms\n    - 1.1 Leaving\n2. Dryer\nText"
    );
    assert_eq!(typed_indents("A\n\tb\n\tc"), "A\n- b\n- c");
    assert_eq!(typed_indents("A\n  b\n   c"), "A\n- b\n - c");
    // a point's own lines and its sub-points
    let list = "- a\n  more of a\n  - b\n    more of b";
    assert_eq!(typed_indents(list), list);
    // a point that is indented is a point without a second mark
    assert_eq!(
        typed_indents("A\n    - b\n    * c\n    3. d"),
        "A\n- b\n* c\n3. d"
    );
    // code stays code
    let code = "A\n```\n    let x = 1;\n```\nB";
    assert_eq!(typed_indents(code), code);
    // one space is no indentation
    assert_eq!(typed_indents("A\n b"), "A\n b");
}

/// A decision's own lines: the points below it and the lines indented under it, until
/// something of its own (a task, another decision, a label).
#[test]
fn a_decision_keeps_the_lines_that_belong_to_it() {
    let r = parse(
        "Minutes\n\nDryer:\n- ✅ we buy one\n  - 1000 € at most\n    - from the house cash box\n  - ➡️ Ben orders it\n    - by Friday\n- ✅ it stands in the bathroom\n  only in winter\nThanks everyone",
        Source::Chat,
    );
    let decisions: Vec<(&str, Vec<(usize, &str)>)> = (r.items.iter())
        .filter(|i| decides(i.kind))
        .map(|i| {
            let details = i
                .details
                .iter()
                .map(|d| (d.level, d.text.as_str()))
                .collect();
            (i.text.as_str(), details)
        })
        .collect();
    assert_eq!(
        decisions,
        [
            (
                "we buy one",
                vec![(1, "1000 € at most"), (2, "from the house cash box")]
            ),
            ("it stands in the bathroom", vec![(1, "only in winter")]),
        ]
    );
    // the task under the decision is a task with its own line, not a part of the decision
    assert_eq!(items(&r, Kind::Task).len(), 1);
}

/// What a line is told by: a sure mark or a decision's word makes it explicit, a mark that
/// people also use for a remark does not; what stands in a quote, in a discussion or in a
/// list of something else is an aside.
#[test]
fn items_say_how_sure_and_where_they_are() {
    let r = parse(
        "Minutes\n\n✅ a\n❌ b\n❌ Rejected: c\nDecision: d\n> Decision: e\n\nDiscussion:\n- Decision: f\n\nTasks:\n- ✅ g\n- Decision: h",
        Source::Chat,
    );
    let flags: Vec<(&str, bool, bool)> = (r.items.iter())
        .filter(|i| decides(i.kind))
        .map(|i| (i.text.as_str(), i.explicit, i.aside))
        .collect();
    assert_eq!(
        flags,
        [
            ("a", true, false),
            ("b", false, false),
            ("c", true, false),
            ("d", true, false),
            ("e", true, true),
            ("f", true, true),
            ("g", true, true),
            ("h", true, false),
        ],
        "{:?}",
        r.items
    );
}
