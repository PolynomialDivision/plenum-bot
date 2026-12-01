//! What of the minutes goes into the chat (`!minutes full|link|confidential`).

use super::*;

async fn say(e: &Engine<FakeWiki, FakeChat>, who: &Sender, s: &str, now: DateTime<Utc>) -> String {
    e.command(&room(), who, cmd(s), now).await
}

#[tokio::test]
async fn a_confidential_meeting_keeps_its_minutes_in_the_wiki_and_out_of_the_chat() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    let house: OwnedUserId = "@ben:house.org".try_into().unwrap();
    e.set_people(&People::new(vec![DirPerson {
        id: "u-ben".into(),
        username: "ben".into(),
        name: "Ben Berg".into(),
        active: true,
        accounts: vec![house.clone()],
        groups: Default::default(),
        house: Some(house),
        links: Vec::new(),
        choice: Choice::None,
        stay_until: None,
    }]));
    let now = at(2026, 10, 20, 12, 0);
    let a = e
        .command(&room(), &anna(), cmd("!minutes confidential"), now)
        .await;
    assert!(
        a.starts_with("🔒 House plenum on Sunday, 1 November 2026 at 19:00"),
        "the next meeting: {a}"
    );
    e.command(&room(), &anna(), cmd("!top Müll"), now).await;

    e.tick(at(2026, 10, 29, 19, 0)).await; // prepared and announced
    let doc = e.wiki.by_title("House plenum 2026-11-01").expect("made");
    assert!(doc.text.contains("### Müll"), "chat items still go in");
    let a = e
        .command(&room(), &anna(), cmd("!top Kaffee"), at(2026, 10, 30, 9, 0))
        .await;
    assert!(a.contains("On the page") && !a.contains("wiki.test"), "{a}");
    let a = e
        .command(&room(), &anna(), cmd("!plenum"), at(2026, 10, 30, 9, 0))
        .await;
    assert!(
        a.contains("Minutes: confidential") && !a.contains("2026-11-01"),
        "{a}"
    );
    e.tick(at(2026, 11, 1, 18, 30)).await; // the reminder
    edit_doc(e, "House plenum 2026-11-01", |t| {
        t.push_str(
            "\nDecision: Kompost kommt.\n- [ ] @[Ben Berg](mention://m1/user/u1): Tonne kaufen\n",
        );
        // both topics were dealt with (a topic carried on would make December
        // confidential too: a_topic_from_a_confidential_meeting_keeps_the_next_one_quiet)
        *t = t.replace("**Result:**", "**Result:** done");
    });
    e.tick(at(2026, 11, 2, 9, 0)).await; // the result box (in the wiki only)
    e.tick(at(2026, 11, 2, 9, 1)).await; // closed

    let texts = e.chat.texts();
    assert_eq!(texts.len(), 3, "announcement, reminder, closed: {texts:?}");
    for t in &texts {
        for secret in ["wiki.test", "Kompost", "Tonne", "Ben", "Müll", "item"] {
            assert!(!t.contains(secret), "{secret} in {t}");
        }
    }
    assert!(texts[2].contains("are closed") && texts[2].contains("confidential"));
    assert!(
        e.chat.files.lock().unwrap().is_empty(),
        "no PDF in the room"
    );
    assert!(e.chat.pinged.lock().unwrap().is_empty(), "nobody pinged");
    // The wiki got everything as always.
    let decisions = e.wiki.by_title("House plenum: Decisions").unwrap();
    assert!(
        decisions.text.contains("* Kompost kommt."),
        "{}",
        decisions.text
    );
    if e.pdf.enabled {
        assert_eq!(e.wiki.attachments.lock().unwrap().len(), 1);
    }

    // The open task comes along to December's minutes, which are shared in full: its
    // summary has December's own task, not the one from the confidential meeting.
    e.tick(at(2026, 12, 3, 19, 0)).await;
    let december = e.wiki.by_title("House plenum 2026-12-06").expect("made");
    assert!(december.text.contains("Tonne kaufen"), "{}", december.text);
    assert!(e.chat.texts()[3].contains("wiki.test/doc/house-plenum-2026-12-06"));
    edit_doc(e, "House plenum 2026-12-06", |t| {
        t.push_str("\n- [ ] Cara: Liste schreiben\n")
    });
    e.tick(at(2026, 12, 7, 9, 0)).await;
    e.tick(at(2026, 12, 7, 9, 1)).await;
    let summary = e.chat.texts().last().unwrap().clone();
    assert!(summary.contains("- Cara: Liste schreiben"), "{summary}");
    assert!(!summary.contains("Tonne"), "{summary}");
    assert!(e.chat.pinged.lock().unwrap().is_empty());
    if e.pdf.enabled {
        // December's PDF in the room leaves the task out; the wiki's has it
        let wiki = e.wiki.attachments.lock().unwrap()[1].2;
        let room = e.chat.files.lock().unwrap()[0].2;
        assert!(room < wiki, "room {room} bytes, wiki {wiki}");
    }
}

#[tokio::test]
async fn link_only_shares_the_link_and_nothing_from_the_minutes() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await; // announced in full, as before
    assert!(e.chat.texts()[0].contains("the page for its topics and minutes is open"));
    let a = e
        .command(
            &room(),
            &anna(),
            cmd("!minutes link"),
            at(2026, 10, 30, 9, 0),
        )
        .await;
    assert!(a.starts_with("🔗"), "{a}");
    edit_doc(e, "House plenum 2026-11-01", |t| {
        t.push_str("\nDecision: Kompost kommt.\n- [ ] Ben: Tonne kaufen\n")
    });
    e.tick(at(2026, 11, 1, 18, 30)).await;
    e.tick(at(2026, 11, 2, 9, 0)).await;
    e.tick(at(2026, 11, 2, 9, 1)).await;
    let texts = e.chat.texts();
    assert_eq!(texts.len(), 3, "{texts:?}");
    let link = "https://wiki.test/doc/house-plenum-2026-11-01";
    assert!(
        texts[1].contains(link) && texts[2].contains(link),
        "{texts:?}"
    );
    assert!(texts[2].contains("are closed"));
    assert!(!texts[2].contains("Kompost") && !texts[2].contains("Tonne"));
    assert!(
        e.chat.files.lock().unwrap().is_empty(),
        "no PDF in the room"
    );
    let st = e.state.lock().await;
    assert!(
        st.plenums["house"].meetings["house-series#2026-11-01"]
            .close
            .done
    );
    assert_eq!(st.plenums["house"].withheld_tasks, ["Ben: Tonne kaufen"]);
}

#[tokio::test]
async fn a_change_reaches_a_close_that_failed_and_holds_after_a_restart() {
    let mut t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    edit_doc(e, "House plenum 2026-11-01", |t| {
        t.push_str("\nDecision: Kompost kommt.\n")
    });
    // The close begins while Matrix is down: what is for the wiki is done, the chat fails.
    *e.chat.fail.lock().unwrap() = true;
    e.tick(at(2026, 11, 2, 9, 0)).await;
    assert!(
        !e.state.lock().await.plenums["house"].meetings["house-series#2026-11-01"]
            .close
            .done
    );
    // Before the next try someone makes it confidential: the meeting whose minutes are open.
    let a = e
        .command(
            &room(),
            &anna(),
            cmd("!minutes confidential"),
            at(2026, 11, 2, 9, 1),
        )
        .await;
    assert!(a.contains("Sunday, 1 November 2026"), "{a}");
    assert!(
        a.contains("in the chat already"),
        "the announcement had the link: {a}"
    );

    restart(&mut t).await;
    let e = &t.engine;
    e.tick(at(2026, 11, 2, 9, 2)).await;
    let texts = e.chat.texts();
    assert_eq!(texts.len(), 1, "{texts:?}");
    assert!(texts[0].contains("confidential") && !texts[0].contains("Kompost"));
    assert!(e.chat.files.lock().unwrap().is_empty());
    let decisions = e.wiki.by_title("House plenum: Decisions").unwrap();
    assert_eq!(decisions.text.matches("Kompost kommt").count(), 1);
    e.tick(at(2026, 11, 2, 9, 3)).await;
    assert_eq!(e.chat.texts().len(), 1, "closed once");
}

#[tokio::test]
async fn everyone_shares_less_and_only_some_share_more_again() {
    let mut p = plenum("house", "House plenum", "!house:x");
    p.organizers = HashSet::from(["@orga:x".try_into().unwrap()]);
    let t = setup(vec![p]);
    let e = &t.engine;
    let now = at(2026, 10, 20, 12, 0);
    let (anna, ben) = (anna(), person("@ben:x", "Ben"));
    let (orga, admin) = (person("@orga:x", "Orga"), person("@admin:x", "Admin"));
    let say = |who, s| say(e, who, s, now);
    assert!(say(&anna, "!minutes confidential").await.starts_with("🔒"));
    assert!(say(&ben, "!minutes full").await.starts_with("⛔"));
    assert!(
        say(&ben, "!minutes link").await.starts_with("⛔"),
        "link shares more"
    );
    assert!(say(&anna, "!minutes confidential")
        .await
        .contains("already so"));
    // who set it takes it back
    assert!(say(&anna, "!minutes link").await.starts_with("🔗"));
    assert!(say(&ben, "!minutes confidential").await.starts_with("🔒"));
    assert!(
        say(&anna, "!minutes full").await.starts_with("⛔"),
        "Ben set it now"
    );
    assert!(say(&orga, "!minutes link").await.starts_with("🔗"));
    assert!(say(&admin, "!minutes full").await.starts_with("📋"));
    let st = e.state.lock().await;
    let m = &st.plenums["house"].meetings["house-series#2026-11-01"];
    assert_eq!(m.publication, Some(Publication::Full));
    assert_eq!(m.publication_by.as_deref(), Some("@admin:x"));
    assert!(!m.created, "a setting makes no protocol early");
}

#[tokio::test]
async fn a_plenum_can_be_confidential_by_default() {
    let mut p = plenum("finance", "Finance plenum", "!house:x");
    p.publication = Publication::Confidential;
    let t = setup(vec![p]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    let texts = e.chat.texts();
    assert!(
        texts[0].starts_with("🔒") && !texts[0].contains("wiki.test"),
        "{texts:?}"
    );
    // sharing more than the config says is for the organizers and the admins
    let a = e
        .command(
            &room(),
            &anna(),
            cmd("!minutes link"),
            at(2026, 10, 30, 9, 0),
        )
        .await;
    assert!(a.starts_with("⛔"), "{a}");
    let admin = person("@admin:x", "Admin");
    let a = e
        .command(
            &room(),
            &admin,
            cmd("!minutes link"),
            at(2026, 10, 30, 9, 0),
        )
        .await;
    assert!(a.starts_with("🔗"), "{a}");
    e.tick(at(2026, 11, 1, 18, 30)).await;
    assert!(e.chat.texts()[1].contains("wiki.test/doc/finance-plenum-2026-11-01"));
}

#[tokio::test]
async fn a_day_picks_the_meeting_and_the_setting_follows_it_through_the_calendar() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    let now = at(2026, 10, 20, 12, 0);
    let anna = anna();
    let say = |s, now| say(e, &anna, s, now);
    calendar(
        e,
        "house",
        |l| l.push(occ("next-year", "2027-12-06 19:00")),
        now,
    )
    .await;
    let a = say("!minutes confidential 6.12.", now).await;
    assert!(
        a.contains("Sunday, 6 December 2026"),
        "the next 6 December: {a}"
    );
    let a = say("!minutes confidential 7.12.", now).await;
    assert!(a.contains("no open meeting on 7 Dec"), "{a}");
    calendar(
        e,
        "house",
        |l| l.push(occ("extra", "2026-12-06 10:00")),
        now,
    )
    .await;
    let a = say("!minutes link 6.12.", now).await;
    assert!(
        a.contains("several meetings") && a.contains("10:00, 19:00"),
        "{a}"
    );
    let a = say("!minutes link 6.12. 10:00", now).await;
    assert!(a.starts_with("🔗") && a.contains("10:00"), "{a}");
    let a = say("!plenum", now).await;
    assert!(
        a.contains("In the chat: the link, and after"),
        "November in full: {a}"
    );

    // November is shared as always.
    e.tick(at(2026, 10, 29, 19, 0)).await;
    e.tick(at(2026, 11, 2, 9, 0)).await;
    e.tick(at(2026, 11, 2, 9, 1)).await;
    assert!(e.chat.texts()[0].contains("wiki.test"));
    let a = say("!minutes confidential 1.11.", at(2026, 11, 2, 10, 0)).await;
    assert!(a.contains("closed already"), "{a}");

    // December's meeting moves a day in the calendar: it keeps its setting.
    calendar(
        e,
        "house",
        |l| {
            for o in l.iter_mut().filter(|o| o.id == "house-series#2026-12-06") {
                *o = occ(&o.id.clone(), "2026-12-07 19:00");
            }
        },
        at(2026, 11, 20, 12, 0),
    )
    .await;
    e.tick(at(2026, 12, 4, 19, 0)).await;
    // its page opens once the extra meeting on the 6th is over, or a day before
    e.tick(at(2026, 12, 6, 19, 0)).await;
    let texts = e.chat.texts();
    let december: Vec<&String> = texts
        .iter()
        .filter(|t| t.contains("7 December 2026"))
        .collect();
    assert_eq!(december.len(), 1, "{texts:?}");
    assert!(december[0].starts_with("🔒") && !december[0].contains("wiki.test"));
    let extra: Vec<&String> = texts.iter().filter(|t| t.contains("10:00")).collect();
    assert!(
        extra
            .iter()
            .all(|t| !t.contains("Decisions") && !t.contains("summary")),
        "{extra:?}"
    );
}
