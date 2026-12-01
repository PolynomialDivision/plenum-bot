//! The meetings from the calendar to their pages (meetings.rs).

use super::*;

#[tokio::test]
async fn a_meeting_from_preparation_to_summary() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;

    // An item before the protocol exists waits for it.
    let a = e
        .command(&room(), &anna(), cmd("!top Müll"), at(2026, 10, 20, 12, 0))
        .await;
    assert!(a.contains("Noted"), "{a}");

    e.tick(at(2026, 10, 28, 18, 59)).await; // 4 days before: nothing yet
    assert!(e.wiki.by_title("House plenum 2026-11-01").is_none());

    e.tick(at(2026, 10, 29, 19, 0)).await; // 3 days before: prepared and announced
    let doc = e
        .wiki
        .by_title("House plenum 2026-11-01")
        .expect("protocol");
    assert!(
        doc.text
            .contains("### Müll\n\n**From:** Anna (from the chat)\n\n**Result:**"),
        "{}",
        doc.text
    );
    assert!(e.wiki.by_title("House plenum: Template").is_some());
    assert!(e.wiki.by_title("House plenum: Decisions").is_some());
    let texts = e.chat.texts();
    assert_eq!(texts.len(), 1);
    assert!(
        texts[0].contains("https://wiki.test/doc/house-plenum-2026-11-01"),
        "{}",
        texts[0]
    );
    assert_eq!(e.chat.kinds(), [Notice::Link]);

    // Ticks change nothing more; a second item goes straight into the document.
    e.tick(at(2026, 10, 29, 19, 1)).await;
    assert_eq!(e.chat.texts().len(), 1);
    let a = e
        .command(
            &room(),
            &anna(),
            cmd("!top Kaffee\nWe need a new machine."),
            at(2026, 10, 30, 9, 0),
        )
        .await;
    assert!(a.contains("On the page"), "{a}");
    let doc = e.wiki.by_title("House plenum 2026-11-01").unwrap();
    // above the marker, which stays below it for the next one
    let marker = page::TOPIC_MARKER;
    assert!(
        doc.text.contains(&format!(
            "### Kaffee\n\n**From:** Anna (from the chat)\n\nWe need a new machine.\n\n**Result:**\n\n{marker}"
        )),
        "{}",
        doc.text
    );
    let titles: Vec<String> = page::topics(&doc.text).iter().map(|t| t.title()).collect();
    assert_eq!(titles, ["Müll", "Kaffee"]);

    e.tick(at(2026, 11, 1, 18, 30)).await; // the reminder
    assert!(e.chat.texts()[1].contains("starts at 19:00"));

    // During the meeting: a result for Müll, Kaffee not reached, a task.
    {
        let mut docs = e.wiki.docs.lock().unwrap();
        let (d, _) = docs
            .iter_mut()
            .find(|(d, _)| d.title == "House plenum 2026-11-01")
            .unwrap();
        d.text = d.text.replacen(
            "**Result:**",
            "**Result:** talked\n\nDecision: Kompost kommt.",
            1,
        );
        d.text.push_str("\n- [ ] Ben: Tonne kaufen\n");
    }
    e.tick(at(2026, 11, 1, 21, 0)).await; // just ended: not closed yet
    assert_eq!(e.chat.texts().len(), 2);
    e.tick(at(2026, 11, 2, 9, 0)).await; // 12 h after the end: the result box goes in
    assert_eq!(e.chat.texts().len(), 2);
    let doc = e.wiki.by_title("House plenum 2026-11-01").unwrap();
    assert!(doc.text.contains("✅ Müll: Kompost kommt."), "{}", doc.text);
    assert!(
        doc.text
            .contains("- ⏭️ On the next page: Kaffee (not reached)"),
        "{}",
        doc.text
    );
    assert!(!doc.text.contains(page::RESULT_MARKER));
    e.tick(at(2026, 11, 2, 9, 1)).await; // seen there: closed
    let texts = e.chat.texts();
    assert_eq!(texts.len(), 3, "{texts:?}");
    assert!(texts[2].contains("- Kompost kommt."), "{}", texts[2]);
    assert!(texts[2].contains("- Ben: Tonne kaufen"));
    let decisions = e.wiki.by_title("House plenum: Decisions").unwrap();
    assert!(decisions.text.contains("### [House plenum 2026-11-01](https://wiki.test/doc/house-plenum-2026-11-01)\n\n* Kompost kommt."), "{}", decisions.text);
    if e.pdf.enabled {
        assert_eq!(e.wiki.attachments.lock().unwrap().len(), 1);
        assert_eq!(e.chat.files.lock().unwrap().len(), 1);
        let doc = e.wiki.by_title("House plenum 2026-11-01").unwrap();
        assert!(doc.text.contains(
            "The minutes as a PDF:\n\n[House plenum 2026-11-01.pdf](/api/attachments.redirect?id=att-1)"
        ));
    }

    // Done is done.
    e.tick(at(2026, 11, 2, 10, 0)).await;
    assert_eq!(e.chat.texts().len(), 3);
    assert_eq!(
        decisions.text,
        e.wiki.by_title("House plenum: Decisions").unwrap().text
    );
    // The topic not reached is on the next page once it opens, with where it comes from.
    e.tick(at(2026, 12, 3, 19, 0)).await;
    let next = e
        .wiki
        .by_title("House plenum 2026-12-06")
        .expect("next page");
    assert!(
        next.text
            .contains("### Kaffee\n\n*Carried over from the [plenum on "),
        "{}",
        next.text
    );
    assert!(next.text.contains("We need a new machine."));
    assert!(!next.text.contains("### Müll"));
    assert!(next.text.contains("- [ ] Ben: Tonne kaufen"));
    e.tick(at(2026, 12, 3, 19, 1)).await; // seen there: no longer waiting
    assert!(e.state.lock().await.plenums["house"].open_topics.is_empty());
    let next2 = e.wiki.by_title("House plenum 2026-12-06").unwrap();
    assert_eq!(next2.text.matches("### Kaffee").count(), 1);
}

#[tokio::test]
async fn a_failed_step_is_repeated_and_the_done_ones_are_not() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    *e.wiki.fail.lock().unwrap() = true;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    assert!(e.wiki.docs.lock().unwrap().is_empty());
    *e.wiki.fail.lock().unwrap() = false;
    *e.chat.fail.lock().unwrap() = true; // created, but the announcement fails
    e.tick(at(2026, 10, 29, 19, 1)).await;
    assert!(e.wiki.by_title("House plenum 2026-11-01").is_some());
    assert!(e.chat.texts().is_empty());
    *e.chat.fail.lock().unwrap() = false;
    e.tick(at(2026, 10, 29, 19, 2)).await;
    e.tick(at(2026, 10, 29, 19, 3)).await;
    assert_eq!(e.chat.texts().len(), 1);
    let protocols = e
        .wiki
        .docs
        .lock()
        .unwrap()
        .iter()
        .filter(|(d, _)| d.title.starts_with("House plenum 2026"))
        .count();
    assert_eq!(protocols, 1, "no second protocol");
}

#[tokio::test]
async fn a_restart_finds_the_protocol_it_created_before_the_crash() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    // As if the bot had crashed after creating the document but before saving it.
    {
        let mut st = e.state.lock().await;
        let m = st
            .plenums
            .get_mut("house")
            .unwrap()
            .meetings
            .values_mut()
            .next()
            .unwrap();
        m.created = false;
        m.announce = Default::default();
    }
    e.tick(at(2026, 10, 29, 19, 1)).await;
    let protocols = e
        .wiki
        .docs
        .lock()
        .unwrap()
        .iter()
        .filter(|(d, _)| d.title.starts_with("House plenum 2026"))
        .count();
    assert_eq!(protocols, 1);
}

#[tokio::test]
async fn the_bot_closes_early_on_request_and_skips_what_it_missed() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    let a = e
        .command(
            &room(),
            &anna(),
            cmd("!minutes done"),
            at(2026, 10, 30, 12, 0),
        )
        .await;
    assert!(a.contains("no open minutes"), "not started yet: {a}");
    // while it is on, only an organizer or an admin closes it (a close is final)
    let a = e
        .command(
            &room(),
            &anna(),
            cmd("!minutes done"),
            at(2026, 11, 1, 20, 0),
        )
        .await;
    assert!(a.contains("on until 21:00"), "{a}");
    let admin = Sender {
        id: "@admin:x".try_into().unwrap(),
        name: "Admin".into(),
    };
    let a = e
        .command(
            &room(),
            &admin,
            cmd("!minutes done"),
            at(2026, 11, 1, 20, 0),
        )
        .await;
    assert!(a.contains("is closed in a moment"), "{a}");
    e.tick(at(2026, 11, 1, 20, 1)).await;
    e.tick(at(2026, 11, 1, 20, 2)).await;
    assert!(e.chat.texts().last().unwrap().contains("are closed:"));

    // The December meeting passes while the bot is down: skipped, not prepared late.
    e.tick(at(2026, 12, 7, 12, 0)).await;
    assert!(e.wiki.by_title("House plenum 2026-12-06").is_none());
    let st = e.state.lock().await;
    assert!(st.plenums["house"].meetings["house-series#2026-12-06"].skipped);
}

#[tokio::test]
async fn the_calendar_cancels_adds_and_brings_back_dates() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    let now = at(2026, 10, 20, 12, 0);
    // cancelled before it was prepared: no protocol, nothing said
    calendar(
        e,
        "house",
        |l| l.retain(|o| o.id != "house-series#2026-11-01"),
        now,
    )
    .await;
    // an extra date
    calendar(
        e,
        "house",
        |l| l.push(occ("extra-1", "2026-11-04 20:00")),
        now,
    )
    .await;
    let a = e.command(&room(), &anna(), cmd("!plenum"), now).await;
    assert!(
        a.contains("Next meeting: Wednesday, 4 November 2026 at 20:00"),
        "{a}"
    );
    assert!(a.contains("calendar “House plenum”"), "{a}");
    e.tick(at(2026, 10, 29, 19, 0)).await;
    assert!(e.wiki.by_title("House plenum 2026-11-01").is_none());
    e.tick(at(2026, 11, 1, 20, 0)).await;
    assert!(e.wiki.by_title("House plenum 2026-11-04").is_some());
    assert_eq!(e.chat.texts().len(), 1, "announced once");

    // announced, then cancelled: said once, the protocol stays
    e.tick(at(2026, 12, 3, 19, 0)).await; // 6.12. announced (and the 4.11. closing)
    e.tick(at(2026, 12, 3, 19, 1)).await;
    let before = e.chat.texts().len();
    assert!(e.chat.texts().iter().any(|t| t.contains("6 December 2026")));
    calendar(
        e,
        "house",
        |l| l.retain(|o| o.id != "house-series#2026-12-06"),
        at(2026, 12, 4, 9, 0),
    )
    .await;
    e.tick(at(2026, 12, 4, 9, 0)).await;
    e.tick(at(2026, 12, 4, 9, 1)).await;
    let texts = e.chat.texts();
    assert_eq!(texts.len(), before + 1, "{texts:?}");
    let last = texts.last().unwrap();
    assert!(
        last.contains("cancelled") && last.contains("6 December 2026"),
        "{last}"
    );
    // the page stays, its title says it
    assert!(e
        .wiki
        .by_title("House plenum 2026-12-06 (cancelled)")
        .is_some());
    e.tick(at(2026, 12, 6, 18, 30)).await; // no reminder for it
    assert_eq!(e.chat.texts().len(), before + 1);

    // the old commands point to the calendar
    let a = e
        .command(&room(), &anna(), cmd("!plenum cancel 3.1."), now)
        .await;
    assert!(a.contains("Nextcloud calendar"), "{a}");
}

#[tokio::test]
async fn a_cancelled_meeting_that_comes_back_goes_on() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await; // 1.11. announced
    let gone = e.state.lock().await.plenums["house"].occurrences.clone();
    calendar(
        e,
        "house",
        |l| l.retain(|o| o.id != "house-series#2026-11-01"),
        at(2026, 10, 30, 9, 0),
    )
    .await;
    e.tick(at(2026, 10, 30, 9, 0)).await;
    assert!(e.chat.texts().last().unwrap().contains("cancelled"));
    // undone in the calendar: the meeting goes on with its protocol
    e.apply_calendar("house", gone, at(2026, 10, 30, 10, 0))
        .await;
    // the room was told it is cancelled: it hears at once that it is on again
    e.tick(at(2026, 10, 30, 10, 0)).await;
    let texts = e.chat.texts();
    assert_eq!(texts.len(), 3, "{texts:?}");
    assert!(
        texts[2].starts_with("📝 **House plenum** on Sunday, 1 November"),
        "{}",
        texts[2]
    );
    e.tick(at(2026, 11, 1, 18, 30)).await;
    assert!(e.chat.texts().last().unwrap().contains("starts at 19:00"));
}

#[tokio::test]
async fn the_calendar_unread_changes_nothing() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    // a calendar that was never read knows nothing: nothing is cancelled
    {
        let mut st = e.state.lock().await;
        let ps = st.plenums.get_mut("house").unwrap();
        ps.calendar_read = None;
        ps.occurrences.clear();
    }
    e.tick(at(2026, 10, 30, 9, 0)).await;
    assert_eq!(e.chat.texts().len(), 1);
    assert!(!e.state.lock().await.plenums["house"].meetings["house-series#2026-11-01"].cancelled);
}

#[tokio::test]
async fn a_chat_item_changes_nothing_else_and_decides_nothing() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    edit_doc(e, "House plenum 2026-11-01", |t| {
        t.push_str("\n* Variante [x] Hof oder [ ] Keller\n")
    });
    let a = e
        .command(
            &room(),
            &anna(),
            cmd("!top Decision: Kasse an Anna [ ] sofort"),
            at(2026, 10, 30, 9, 0),
        )
        .await;
    assert!(a.contains("On the page"), "{a}");
    let doc = e.wiki.by_title("House plenum 2026-11-01").unwrap();
    assert!(
        doc.text.contains("* Variante [x] Hof oder [ ] Keller"),
        "untouched: {}",
        doc.text
    );
    assert!(
        doc.text
            .contains("### Decision: Kasse an Anna \\[ \\] sofort\n\n**From:** Anna"),
        "{}",
        doc.text
    );
    let a = e
        .command(
            &room(),
            &anna(),
            cmd("!minutes done"),
            at(2026, 11, 1, 21, 5),
        )
        .await;
    assert!(a.contains("is closed in a moment"), "{a}");
    e.tick(at(2026, 11, 1, 21, 6)).await;
    e.tick(at(2026, 11, 1, 21, 7)).await;
    let summary = e.chat.texts().last().unwrap().clone();
    assert!(summary.contains("No decisions"), "{summary}");
    assert!(!summary.contains("Kasse"), "{summary}");
}

#[tokio::test]
async fn a_page_of_the_old_template_gets_agenda_lines() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    // as the pages made before 2026-11-07 are
    edit_doc(e, "House plenum 2026-11-01", |t| {
        *t = format!(
            "## Agenda\n\n* Hof (Ben)\n\n{}\n\n## Minutes\n",
            protocol::TOP_MARKER
        )
    });
    let a = e
        .command(
            &room(),
            &anna(),
            cmd("!top Decision: Kasse an Anna [ ] sofort"),
            at(2026, 10, 30, 9, 0),
        )
        .await;
    assert!(a.contains("On the page"), "{a}");
    let doc = e.wiki.by_title("House plenum 2026-11-01").unwrap();
    assert!(
        doc.text.contains(&format!(
            "* Item: Decision: Kasse an Anna ( ) sofort (Anna)\n\n{}",
            protocol::TOP_MARKER
        )),
        "{}",
        doc.text
    );
    assert!(protocol::extract(&doc.text).decisions.is_empty());
}

#[tokio::test]
async fn without_the_marker_items_go_under_a_heading_of_their_own() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    edit_doc(e, "House plenum 2026-11-01", |t| {
        *t = t.replace(page::TOPIC_MARKER, "")
    });
    for item in ["!top Garten", "!top Keller"] {
        e.command(&room(), &anna(), cmd(item), at(2026, 10, 30, 9, 0))
            .await;
    }
    // without the marker: at the end of the topics, so they are read as topics
    let doc = e.wiki.by_title("House plenum 2026-11-01").unwrap();
    let titles: Vec<String> = page::topics(&doc.text).iter().map(|t| t.title()).collect();
    assert_eq!(titles, ["Garten", "Keller"], "{}", doc.text);
    // and on a page without topics at all, under a heading of their own at the end
    edit_doc(e, "House plenum 2026-11-01", |t| {
        *t = "Notes only.\n".to_owned()
    });
    e.command(&room(), &anna(), cmd("!top Dach"), at(2026, 10, 30, 9, 0))
        .await;
    let doc = e.wiki.by_title("House plenum 2026-11-01").unwrap();
    assert!(
        doc.text
            .ends_with("## New items from the chat\n\n* Dach (Anna)"),
        "{}",
        doc.text
    );
    edit_doc(e, "House plenum 2026-11-01", |t| {
        *t = protocol::render_template(
            protocol::DEFAULT_TEMPLATE,
            &e.plenums[0],
            "2026-11-01 19:00".parse().unwrap(),
            &[],
        )
    });
    e.command(&room(), &anna(), cmd("!top Garten"), at(2026, 10, 30, 9, 0))
        .await;
    // Sent again (a lost answer, a second try): not twice.
    e.command(&room(), &anna(), cmd("!top Garten"), at(2026, 10, 30, 9, 1))
        .await;
    let doc = e.wiki.by_title("House plenum 2026-11-01").unwrap();
    assert_eq!(doc.text.matches("Garten").count(), 1);
}

#[tokio::test]
async fn one_failing_meeting_does_not_hold_up_the_next() {
    let mut p = plenum("house", "House plenum", "!house:x");
    p.prepare_days = 8;
    let t = setup(vec![p]);
    let e = &t.engine;
    calendar(
        e,
        "house",
        |l| l.push(occ("weekly#2026-11-08", "2026-11-08 19:00")),
        at(2026, 10, 29, 0, 0),
    )
    .await;
    e.tick(at(2026, 10, 29, 19, 0)).await; // Nov 1 and Nov 8 prepared
    delete_doc(e, "House plenum 2026-11-01");
    // Nov 1 closes without a protocol; Nov 8 is unaffected.
    e.tick(at(2026, 11, 2, 9, 0)).await;
    assert!(e.wiki.by_title("House plenum 2026-11-08").is_some());
    let st = e.state.lock().await;
    assert!(
        st.plenums["house"].meetings["house-series#2026-11-01"]
            .close
            .done
    );
}

#[tokio::test]
async fn two_meetings_on_one_day_get_two_protocols() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    calendar(
        e,
        "house",
        |l| l.push(occ("noon", "2026-11-01 12:00")),
        at(2026, 10, 28, 0, 0),
    )
    .await;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    // the evening's page opens a day before, though the noon meeting's is still open
    assert!(e.wiki.by_title("House plenum 2026-11-01 19:00").is_none());
    e.tick(at(2026, 10, 31, 19, 0)).await;
    let titles: Vec<String> = e
        .wiki
        .docs
        .lock()
        .unwrap()
        .iter()
        .map(|(d, _)| d.title.clone())
        .filter(|t| t.starts_with("House plenum 2026-11-01"))
        .collect();
    assert_eq!(titles.len(), 2, "{titles:?}");
    assert!(
        titles
            .iter()
            .any(|t| t.ends_with(" 19:00") || t.ends_with(" 12:00")),
        "{titles:?}"
    );
}

#[tokio::test]
async fn a_failed_save_stops_the_step() {
    let mut t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    // the state file cannot be written (its place is a directory)
    let blocked = t._dir.path().join("blocked");
    std::fs::create_dir_all(blocked.join("x")).unwrap();
    t.engine.state_path = blocked;
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    assert!(
        e.chat.texts().is_empty(),
        "nothing is sent that is not on disk"
    );
    assert!(e.wiki.by_title("House plenum 2026-11-01").is_none());
}

#[tokio::test]
async fn a_move_is_not_lost_when_the_wiki_or_the_room_fails_meanwhile() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await; // announced
    let move_to = |l: &mut Vec<Occurrence>| {
        for o in l.iter_mut().filter(|o| o.id == "house-series#2026-11-01") {
            *o = occ(&o.id, "2026-11-08 18:00");
        }
    };
    calendar(e, "house", move_to, at(2026, 10, 30, 9, 0)).await;
    // Outline and the room are down at the tick that sees the move
    *e.wiki.fail.lock().unwrap() = true;
    *e.chat.fail.lock().unwrap() = true;
    e.tick(at(2026, 10, 30, 9, 0)).await;
    assert_eq!(e.chat.texts().len(), 1);
    // back: renamed and told, from the date the room knew
    *e.wiki.fail.lock().unwrap() = false;
    *e.chat.fail.lock().unwrap() = false;
    e.tick(at(2026, 10, 30, 9, 1)).await;
    assert!(e.wiki.by_title("House plenum 2026-11-08").is_some());
    let texts = e.chat.texts();
    assert_eq!(texts.len(), 2, "{texts:?}");
    assert!(
        texts[1].contains("moved from Sunday, 1 November 2026"),
        "{}",
        texts[1]
    );
}

#[tokio::test]
async fn a_cancellation_is_told_once_the_room_answers_again() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await; // announced
    calendar(
        e,
        "house",
        |l| l.retain(|o| o.id != "house-series#2026-11-01"),
        at(2026, 10, 30, 9, 0),
    )
    .await;
    *e.chat.fail.lock().unwrap() = true;
    e.tick(at(2026, 10, 30, 9, 0)).await;
    *e.chat.fail.lock().unwrap() = false;
    e.tick(at(2026, 10, 30, 9, 1)).await;
    e.tick(at(2026, 10, 30, 9, 2)).await;
    let texts = e.chat.texts();
    assert_eq!(texts.len(), 2, "{texts:?}");
    assert!(texts[1].contains("cancelled"), "{}", texts[1]);
}

#[tokio::test]
async fn a_calendar_made_anew_cancels_nothing_until_it_has_events() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await; // announced
    e.calendar_remade("house").await;
    e.apply_calendar("house", vec![], at(2026, 10, 30, 9, 0))
        .await;
    e.tick(at(2026, 10, 30, 9, 0)).await;
    assert_eq!(e.chat.texts().len(), 1, "nothing cancelled");
    assert_eq!(e.state.lock().await.plenums["house"].occurrences.len(), 9);
    // once it has events again, they count (and the guard is gone)
    e.apply_calendar(
        "house",
        vec![occ("new", "2026-11-04 20:00")],
        at(2026, 10, 30, 10, 0),
    )
    .await;
    let st = e.state.lock().await;
    assert!(!st.plenums["house"].calendar_remade);
    assert_eq!(st.plenums["house"].occurrences.len(), 1);
}

#[tokio::test]
async fn a_meeting_back_after_its_start_is_not_announced_again() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await; // announced
    let all = e.state.lock().await.plenums["house"].occurrences.clone();
    calendar(
        e,
        "house",
        |l| l.retain(|o| o.id != "house-series#2026-11-01"),
        at(2026, 10, 30, 9, 0),
    )
    .await;
    e.tick(at(2026, 10, 30, 9, 0)).await; // cancelled, said
    e.apply_calendar("house", all, at(2026, 11, 1, 19, 30))
        .await;
    e.tick(at(2026, 11, 1, 19, 30)).await;
    let texts = e.chat.texts();
    assert!(
        !texts.iter().skip(2).any(|t| t.starts_with("📋")),
        "no announcement after the start: {texts:?}"
    );
}

#[tokio::test]
async fn organizers_close_early_and_others_may_not() {
    let mut p = plenum("house", "House plenum", "!house:x");
    p.organizers = HashSet::from(["@ben:x".try_into().unwrap()]);
    let t = setup(vec![p]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    let a = e
        .command(
            &room(),
            &anna(),
            cmd("!minutes done"),
            at(2026, 11, 1, 20, 0),
        )
        .await;
    assert!(a.starts_with("⛔"), "{a}");
    let ben = Sender {
        id: "@ben:x".try_into().unwrap(),
        name: "Ben".into(),
    };
    let a = e
        .command(&room(), &ben, cmd("!minutes done"), at(2026, 11, 1, 20, 0))
        .await;
    assert!(a.contains("is closed in a moment"), "{a}");
}

#[tokio::test]
async fn a_reminder_after_the_start_says_so() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 11, 1, 19, 30)).await; // the bot comes back during the meeting
    let texts = e.chat.texts();
    assert!(
        texts.last().unwrap().contains("started at 19:00"),
        "{texts:?}"
    );
}

#[tokio::test]
async fn a_meeting_moved_in_the_calendar_keeps_its_protocol() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await; // 1.11. prepared and announced
    assert_eq!(e.chat.texts().len(), 1);
    let doc = e.wiki.by_title("House plenum 2026-11-01").unwrap();
    // the same occurrence a week later at 18:00 (RECURRENCE-ID: the ID stays)
    let move_to = |l: &mut Vec<Occurrence>| {
        for o in l.iter_mut().filter(|o| o.id == "house-series#2026-11-01") {
            *o = occ(&o.id, "2026-11-08 18:00");
        }
    };
    calendar(e, "house", move_to, at(2026, 10, 30, 9, 0)).await;
    e.tick(at(2026, 10, 30, 9, 0)).await;
    assert!(e.wiki.by_title("House plenum 2026-11-01").is_none());
    let moved = e.wiki.by_title("House plenum 2026-11-08").expect("renamed");
    assert_eq!(moved.id, doc.id, "the same protocol");
    // the room knew the old date: told at once (not only prepare_days before), saying
    // from when; nothing at the old time, nothing again when it is due
    let texts = e.chat.texts();
    assert_eq!(texts.len(), 2, "{texts:?}");
    assert!(
        texts[1].contains("8 November 2026 at 18:00")
            && texts[1].contains("moved from Sunday, 1 November 2026"),
        "{}",
        texts[1]
    );
    e.tick(at(2026, 11, 1, 18, 30)).await;
    e.tick(at(2026, 11, 5, 18, 0)).await;
    assert_eq!(e.chat.texts().len(), 2);
    // moved once more: from the date the room was told last
    calendar(
        e,
        "house",
        |l| {
            for o in l.iter_mut().filter(|o| o.id == "house-series#2026-11-01") {
                *o = occ(&o.id, "2026-11-08 18:30");
            }
        },
        at(2026, 11, 5, 18, 1),
    )
    .await;
    e.tick(at(2026, 11, 5, 18, 1)).await;
    let texts = e.chat.texts();
    assert_eq!(texts.len(), 3, "{texts:?}");
    assert!(
        texts[2].contains("at 18:30")
            && texts[2].contains("moved from Sunday, 8 November 2026 at 18:00"),
        "{}",
        texts[2]
    );
    e.tick(at(2026, 11, 8, 18, 0)).await;
    assert!(e.chat.texts()[3].contains("starts at 18:30"));
    let a = e
        .command(&room(), &anna(), cmd("!plenum"), at(2026, 11, 8, 17, 31))
        .await;
    assert!(
        a.contains("8 November 2026 at 18:30") && a.contains(&moved.url),
        "{a}"
    );
}

#[tokio::test]
async fn a_private_plenum_shows_only_in_its_room_and_to_admins() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x"), finance()]);
    let e = &t.engine;
    let elsewhere: OwnedRoomId = "!botroom:x".try_into().unwrap();
    let now = at(2026, 10, 20, 12, 0);
    let a = e.command(&elsewhere, &anna(), cmd("!plenum"), now).await;
    assert!(
        a.contains("House plenum") && !a.contains("Finance plenum"),
        "{a}"
    );
    let fin: OwnedRoomId = "!fin:x".try_into().unwrap();
    let a = e.command(&fin, &anna(), cmd("!plenum"), now).await;
    assert!(a.contains("Finance plenum"), "{a}");
    let a = e
        .command_in(&elsewhere, &anna(), cmd("!plenum"), now, Scope::AdminDm)
        .await;
    assert!(
        a.contains("Finance plenum") && a.contains("House plenum"),
        "{a}"
    );
}
