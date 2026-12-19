//! The third review's findings (HANDOFF-OPUS.md §18): each test failed before its fix.

use super::*;

#[tokio::test]
async fn late_chat_minutes_reach_the_decision_list_of_a_page_closed_with_a_decision() {
    let mut t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    t.engine.minutes.wait_days = 0;
    let e = &t.engine;
    pages_made(e).await;
    edit_page(e, "House plenum 2026-11-15", |t| {
        t.push_str("\nDecision: Weiter so.\n")
    });
    e.tick(at(2026, 11, 16, 9, 0)).await;
    e.tick(at(2026, 11, 16, 9, 1)).await;
    assert!(closed(e, NOV15));
    // (and the append's answer is lost: the block is there once all the same)
    *e.wiki.lose_append.lock().unwrap() = true;
    let now = at(2026, 11, 16, 12, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await
        .unwrap();
    for minute in 1..4 {
        e.tick(at(2026, 11, 16, 12, minute)).await;
    }
    let d = e.wiki.by_title("House plenum: Decisions").unwrap().text;
    assert_eq!(d.matches("* Weiter so.").count(), 1, "{d}");
    assert_eq!(d.matches("* Räder ohne Schild").count(), 1, "{d}");
    assert!(d.contains("(chat minutes 16 Nov 2026, 12:00)"), "{d}");
}

/// One of two messages withdrawn after a person added a line in its part; the write that
/// takes the part out lands, but its answer is lost: what stayed is still known (and said
/// to who asks about the message).
#[tokio::test]
async fn a_part_withdrawn_whose_write_lost_its_answer_still_says_what_stayed() {
    for lose in [false, true] {
        let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
        let e = &t.engine;
        pages_made(e).await;
        let now = at(2026, 11, 16, 10, 0);
        e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
            .await
            .unwrap();
        let part2 = "Protokoll Teil 2\nAufgabe: Ben fragt den Hausmeister";
        e.message(&room(), msg("$m2", "Ben", part2, now), now)
            .await
            .unwrap();
        edit_copy(e, |t| t.push_str("\n\nCara: die Farbe ist im Keller."));
        *e.wiki.lose_answer.lock().unwrap() = lose;
        e.redacted(&room(), "$m2", at(2026, 11, 16, 11, 0))
            .await
            .unwrap();
        for minute in 1..4 {
            e.tick(at(2026, 11, 16, 11, minute)).await;
        }
        let page = nov15_page(e);
        let left = page::withdrawn_section(&page).expect("marked");
        assert_eq!(&page[left.body], "Cara: die Farbe ist im Keller.", "{lose}");
        assert_eq!(page.matches(minutes::WITHDRAWN_LINE).count(), 1, "{page}");
        let f = filing_of(e, NOV15);
        assert!(f.left_of.contains(&"$m2".to_owned()), "{lose}: {f:?}");
        let last = receipt(e, NOV15, 1);
        assert!(last.starts_with("↩️"), "{lose}: {last}");
        assert!(last.contains("are kept there"), "{lose}: {last}");
        assert!(quiet(e) && admin_notes(e).is_empty(), "{lose}");
    }
}
