//! The close of the minutes (close.rs).

use super::*;

#[tokio::test]
async fn a_room_that_refuses_every_message_holds_up_no_close_and_is_reported() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    *e.chat.fail.lock().unwrap() = true;
    let report = e.tick(at(2026, 10, 29, 19, 0)).await; // prepared, not announced
    assert!(e.wiki.by_title("House plenum 2026-11-01").is_some());
    assert!(
        report.failed.iter().any(|f| f.contains("the room")),
        "{report:?}"
    );
    edit_doc(e, "House plenum 2026-11-01", |t| {
        t.push_str("\nDecision: Kompost kommt.\n")
    });
    e.tick(at(2026, 11, 1, 18, 30)).await; // the reminder fails too
    e.tick(at(2026, 11, 2, 9, 0)).await; // the result box
    let report = e.tick(at(2026, 11, 2, 9, 1)).await; // the decisions; the summary fails
    let decisions = e.wiki.by_title("House plenum: Decisions").unwrap().text;
    assert!(decisions.contains("Kompost kommt"), "{decisions}");
    let page = e.wiki.by_title("House plenum 2026-11-01").unwrap().text;
    assert!(page::has_box(&page), "{page}");
    assert!(
        report.failed.iter().any(|f| f.contains("the room")),
        "{report:?}"
    );
}

#[tokio::test]
async fn a_link_to_the_page_in_an_earlier_decision_keeps_no_decision_out() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    edit_doc(e, "House plenum: Decisions", |t| {
        t.push_str("\n\n### [Earlier](https://wiki.test/doc/x)\n\n* As planned on [the next page](https://wiki.test/doc/house-plenum-2026-11-01)\n")
    });
    edit_doc(e, "House plenum 2026-11-01", |t| {
        t.push_str("\nDecision: Kompost kommt.\n")
    });
    e.tick(at(2026, 11, 2, 9, 0)).await;
    e.tick(at(2026, 11, 2, 9, 1)).await;
    let d = e.wiki.by_title("House plenum: Decisions").unwrap().text;
    assert!(d.contains("* Kompost kommt."), "{d}");
}

#[tokio::test]
async fn a_decision_list_that_refuses_the_close_is_reported() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    edit_doc(e, "House plenum 2026-11-01", |t| {
        t.push_str("\nDecision: Kompost kommt.\n")
    });
    *e.wiki.no_append_to.lock().unwrap() = Some("House plenum: Decisions".into());
    e.tick(at(2026, 11, 2, 9, 0)).await; // the result box
    let report = e.tick(at(2026, 11, 2, 9, 1)).await;
    assert!(!report.failed.is_empty(), "{report:?}");
    assert!(
        !e.state.lock().await.plenums["house"].meetings["house-series#2026-11-01"]
            .close
            .done
    );
}

/// The bot makes no PDFs: a close attaches nothing to the page, appends no line about a file
/// to it and sends no file into the room. (The wiki and the chat have no call for either any
/// more; what is checked is what a close leaves on the page and in the room.)
#[tokio::test]
async fn a_close_makes_no_pdf_on_the_page_or_in_the_room() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await; // prepared and announced
    e.tick(at(2026, 11, 1, 18, 30)).await; // the reminder
    edit_doc(e, "House plenum 2026-11-01", |t| {
        t.push_str("\nDecision: Kompost kommt.\n- [ ] Ben: Tonne kaufen\n")
    });
    e.tick(at(2026, 11, 2, 9, 0)).await; // the result box
    let boxed = e.wiki.by_title("House plenum 2026-11-01").unwrap().text;
    let writes = *e.wiki.writes.lock().unwrap();
    e.tick(at(2026, 11, 2, 9, 1)).await; // closed
    let st = e.state.lock().await;
    let c = &st.plenums["house"].meetings["house-series#2026-11-01"].close;
    assert!(c.done && c.summary.done);
    // nothing about a PDF in the state either
    assert!(c.pdf_url.is_none() && !c.pdf_linked && !c.pdf_failed);
    assert!(c.pdf_room.txn.is_none() && !c.pdf_room.done && !c.pdf_room_failed);
    assert_eq!((c.pdf_attempts, c.pdf_room_attempts), (0, 0));
    // the page: the note that the summary went into the room, and nothing else added
    let page = e.wiki.by_title("House plenum 2026-11-01").unwrap().text;
    for no in [page::PDF_LINE, "PDF", ".pdf", "attachments"] {
        assert!(!page.contains(no), "{no} in {page}");
    }
    let note = (page.lines())
        .find(|l| l.starts_with("📤 Summary posted in Matrix"))
        .expect("the note");
    assert_eq!(
        page.replacen(&format!(":::info\n{note}\n:::\n\n"), "", 1),
        boxed,
        "only the note was added"
    );
    // two writes after the box: the decisions into their list, the note onto the page
    assert_eq!(*e.wiki.writes.lock().unwrap(), writes + 2);
    // the room: the announcement, the reminder, the summary; each a text, none a file
    let texts = e.chat.texts();
    assert_eq!(texts.len(), 3, "{texts:?}");
    assert_eq!(
        e.chat.kinds(),
        [Notice::Link, Notice::Reminder, Notice::Summary]
    );
    let summary = &texts[2];
    assert!(summary.contains("- Kompost kommt."), "{summary}");
    assert!(summary.contains("https://wiki.test/doc/house-plenum-2026-11-01"));
    assert!(!summary.contains("PDF"), "{summary}");
    drop(st);
    // done is done: a later tick adds nothing
    e.tick(at(2026, 11, 2, 10, 0)).await;
    assert_eq!(
        e.wiki.by_title("House plenum 2026-11-01").unwrap().text,
        page
    );
    assert_eq!(e.chat.texts().len(), 3);
}

/// A close an image from before left unfinished (its PDF attached and linked, the summary not
/// sent): finished without touching the file's line on the page, and what the state says
/// about the PDF stays as it was (state.rs: for a rollback).
#[tokio::test]
async fn a_close_begun_with_a_pdf_is_finished_and_its_pdf_left_alone() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    let line = format!(
        "\n\n---\n\n{}\n\n[House plenum 2026-11-01.pdf](/api/attachments.redirect?id=att-1)",
        page::PDF_LINE
    );
    edit_doc(e, "House plenum 2026-11-01", |t| {
        t.push_str("\nDecision: Kompost kommt.\n");
        t.push_str(&line);
    });
    let key = "house-series#2026-11-01";
    {
        let mut st = e.state.lock().await;
        let c = &mut st
            .plenums
            .get_mut("house")
            .unwrap()
            .meetings
            .get_mut(key)
            .unwrap()
            .close;
        c.pdf_url = Some("/api/attachments.redirect?id=att-1".into());
        c.pdf_linked = true;
        c.pdf_attempts = 1;
        c.pdf_room.txn = Some("plenum-t1".into());
        c.pdf_room_attempts = 2;
    }
    e.tick(at(2026, 11, 2, 9, 0)).await; // the result box
    e.tick(at(2026, 11, 2, 9, 1)).await; // closed
    let st = State::load(&t._dir.path().join("state.json"))
        .await
        .unwrap();
    let c = &st.plenums["house"].meetings[key].close;
    assert!(c.done);
    assert_eq!(
        c.pdf_url.as_deref(),
        Some("/api/attachments.redirect?id=att-1")
    );
    assert!(c.pdf_linked && !c.pdf_failed && !c.pdf_room.done && !c.pdf_room_failed);
    assert_eq!(c.pdf_room.txn.as_deref(), Some("plenum-t1"));
    assert_eq!((c.pdf_attempts, c.pdf_room_attempts), (1, 2));
    let page = e.wiki.by_title("House plenum 2026-11-01").unwrap().text;
    assert_eq!(page.matches(page::PDF_LINE).count(), 1, "{page}");
    assert!(page.contains(&line), "the line as it was: {page}");
    let summary = e.chat.texts().last().unwrap().clone();
    assert!(
        summary.contains("- Kompost kommt.") && !summary.contains("PDF"),
        "{summary}"
    );
}

#[tokio::test]
async fn two_meetings_on_one_day_keep_their_decisions_and_the_later_ones_tasks() {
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
    e.tick(at(2026, 10, 31, 19, 0)).await; // the evening's page a day before
    edit_doc(e, "House plenum 2026-11-01", |t| {
        t.push_str("\nDecision: noon decides.\n- [ ] Ann: noon task\n")
    });
    edit_doc(e, "House plenum 2026-11-01 19:00", |t| {
        t.push_str("\nDecision: evening decides.\n- [ ] Ben: evening task\n")
    });
    // the evening closes first (asked for), the noon one later (by the time)
    let admin = Sender {
        id: "@admin:x".try_into().unwrap(),
        name: "Admin".into(),
    };
    e.command(
        &room(),
        &admin,
        cmd("!minutes done"),
        at(2026, 11, 1, 19, 30),
    )
    .await;
    e.tick(at(2026, 11, 1, 19, 31)).await;
    e.tick(at(2026, 11, 1, 19, 32)).await;
    e.tick(at(2026, 11, 2, 9, 0)).await;
    e.tick(at(2026, 11, 2, 9, 1)).await;
    let st = e.state.lock().await;
    let ps = &st.plenums["house"];
    let decisions: Vec<&str> = ps.decisions.iter().map(|d| d.text.as_str()).collect();
    assert_eq!(decisions.len(), 2, "{decisions:?}");
    assert!(decisions.contains(&"noon decides.") && decisions.contains(&"evening decides."));
    // the evening's tasks go on: the noon meeting was earlier
    let tasks: Vec<&str> = ps.open_tasks.iter().map(|d| d.text.as_str()).collect();
    assert_eq!(tasks, ["Ben: evening task"]);
}

#[tokio::test]
async fn open_tasks_reach_minutes_made_already() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    // the next meeting two days later: prepared before this one closes
    calendar(
        e,
        "house",
        |l| l.push(occ("soon", "2026-11-03 19:00")),
        at(2026, 10, 28, 0, 0),
    )
    .await;
    e.tick(at(2026, 10, 31, 19, 0)).await;
    edit_doc(e, "House plenum 2026-11-01", |t| {
        t.push_str("\n- [ ] Ben: buy a bin [big]\n")
    });
    e.tick(at(2026, 11, 2, 9, 0)).await; // the 1st closed, the 3rd prepared before
    let next = e.wiki.by_title("House plenum 2026-11-03").unwrap();
    assert!(
        next.text.contains(protocol::OPEN_TASKS_HEADING)
            && next
                .text
                .contains("- [ ] Ben: buy a bin (big) (since 1 Nov 2026)"),
        "{}",
        next.text
    );
    // once
    e.tick(at(2026, 11, 2, 9, 1)).await;
    let again = e.wiki.by_title("House plenum 2026-11-03").unwrap();
    assert_eq!(again.text.matches("Ben: buy a bin").count(), 1);
}

#[tokio::test]
async fn people_mentioned_in_the_minutes_are_mentioned_in_the_chat() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    let person = |username: &str, name: &str, account: &str| {
        let house: OwnedUserId = account.try_into().unwrap();
        DirPerson {
            id: format!("u-{username}"),
            username: username.into(),
            name: name.into(),
            email: None,
            active: true,
            groups: Default::default(),
            stay_until: None,
            matrix: mxbot_common::directory::Matrix {
                house,
                linked: Vec::new(),
                preferred: None,
            },
        }
    };
    e.set_people(&People::new(vec![
        person("ben", "Ben Berg", "@ben:house.org"),
        person("anna", "Anna", "@anna:house.org"),
        person("anna2", "Anna", "@anna2:house.org"), // two Annas: neither is pinged
    ]));
    e.tick(at(2026, 10, 29, 19, 0)).await;
    {
        let mut docs = e.wiki.docs.lock().unwrap();
        let (d, _) = docs
            .iter_mut()
            .find(|(d, _)| d.title == "House plenum 2026-11-01")
            .unwrap();
        d.text.push_str(
            "\n- [ ] @[Ben Berg](mention://m1/user/u1): Tonne kaufen\n\
             - [ ] @[Anna](mention://m2/user/u2): Liste\n",
        );
    }
    e.tick(at(2026, 11, 2, 9, 0)).await; // the result box
    e.tick(at(2026, 11, 2, 9, 1)).await; // closed
    let summary = e
        .chat
        .texts()
        .into_iter()
        .find(|t| t.contains("are closed"))
        .expect("the summary");
    assert!(
        summary.contains("[Ben Berg](https://matrix.to/#/@ben:house.org): Tonne kaufen"),
        "{summary}"
    );
    assert!(summary.contains("@Anna: Liste"), "{summary}");
    let pinged = e.chat.pinged.lock().unwrap().clone();
    assert_eq!(pinged.len(), 1);
    assert_eq!(pinged[0].1, vec!["@ben:house.org".to_owned()]);
    // the wiki keeps the mention as it was: the next minutes mention Ben again
    let st = e.state.lock().await;
    let carried: Vec<&str> = st.plenums["house"]
        .open_tasks
        .iter()
        .map(|c| c.text.as_str())
        .collect();
    assert!(
        carried.contains(&"@[Ben Berg](mention://m1/user/u1): Tonne kaufen"),
        "{carried:?}"
    );
}

#[tokio::test]
async fn open_tasks_come_along_to_the_next_protocol_and_the_overview() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    {
        let mut docs = e.wiki.docs.lock().unwrap();
        let (d, _) = docs
            .iter_mut()
            .find(|(d, _)| d.title == "House plenum 2026-11-01")
            .unwrap();
        d.text
            .push_str("\nDecision: Kompost kommt.\n- [ ] Ben: Tonne kaufen\n- [x] Cara: Liste\n");
    }
    e.tick(at(2026, 11, 2, 9, 0)).await; // closed
    let o = e.wiki.by_title("House plenum: Overview").unwrap();
    assert!(
        o.text
            .contains("* Ben: Tonne kaufen (since the [plenum on 1 Nov 2026]"),
        "{}",
        o.text
    );
    assert!(
        o.text.contains("* Kompost kommt. ([1 Nov 2026]"),
        "{}",
        o.text
    );
    assert!(!o.text.contains("Cara: Liste"));
    // the next meeting (3rd Sunday? the rule here: 1st Sunday): 6.12., prepared 3.12.
    e.tick(at(2026, 12, 3, 19, 0)).await;
    let next = e
        .wiki
        .by_title("House plenum 2026-12-06")
        .expect("next protocol");
    assert!(
        next.text
            .contains("- [ ] Ben: Tonne kaufen (since 1 Nov 2026)"),
        "{}",
        next.text
    );
    assert!(!next.text.contains("Cara"));
}
