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

#[tokio::test]
async fn a_pdf_that_does_not_reach_the_room_is_still_in_the_wiki() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    if !e.pdf.enabled {
        return;
    }
    e.tick(at(2026, 10, 29, 19, 0)).await;
    *e.chat.fail_files.lock().unwrap() = true;
    // one tick for the result box, then the PDF's attempts
    for minute in 0..=PDF_ATTEMPTS {
        e.tick(at(2026, 11, 2, 9, minute)).await;
    }
    let summary = e.chat.texts().last().unwrap().clone();
    assert!(summary.contains("are closed:"), "{summary}");
    assert!(
        summary.contains("attached to the minutes in the wiki"),
        "{summary}"
    );
    assert!(!summary.contains("could not be made"), "{summary}");
    assert_eq!(e.wiki.attachments.lock().unwrap().len(), 1, "attached once");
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
            active: true,
            accounts: vec![house.clone()],
            groups: Default::default(),
            house: Some(house),
            links: Vec::new(),
            choice: Choice::None,
            stay_until: None,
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
