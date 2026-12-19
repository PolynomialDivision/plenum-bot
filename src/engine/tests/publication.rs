//! What of a meeting's page comes into the chat (`!minutes full|link|confidential`): the
//! link in the message that it starts and in the answers to commands, and for `full` the
//! page's topics and the open tasks in `!minutes template`. Never the minutes themselves.

use super::*;

async fn say(e: &Engine<FakeWiki, FakeChat>, who: &Sender, s: &str, now: DateTime<Utc>) -> String {
    e.command(&room(), who, cmd(s), now).await
}

#[tokio::test]
async fn a_confidential_meeting_keeps_its_minutes_in_the_wiki_and_out_of_the_chat() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    let now = at(2026, 10, 20, 12, 0);
    let a = e
        .command(&room(), &anna(), cmd("!minutes confidential"), now)
        .await;
    assert!(
        a.starts_with("🔒 House plenum on Sunday, 1 November 2026 at 19:00"),
        "the next meeting: {a}"
    );
    e.command(&room(), &anna(), cmd("!top Müll"), now).await;

    e.tick(at(2026, 10, 29, 19, 0)).await; // prepared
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
    e.tick(at(2026, 11, 1, 19, 0)).await; // it starts
    edit_doc(e, "House plenum 2026-11-01", |t| {
        t.push_str(
            "\nDecision: Kompost kommt.\n- [ ] @[Ben Berg](mention://m1/user/u1): Tonne kaufen\n",
        );
        // both topics were dealt with (a topic carried on would make December
        // confidential too: a_topic_from_a_confidential_meeting_keeps_the_next_one_quiet)
        *t = t.replace("\n**Outcome**", "\n**Outcome**\n\ndone");
    });
    e.tick(at(2026, 11, 2, 9, 0)).await; // the result box (in the wiki only)
    e.tick(at(2026, 11, 2, 9, 1)).await; // closed

    let texts = e.chat.texts();
    assert_eq!(
        texts,
        ["⏰ House plenum starts at 19:00."],
        "its start, without a link"
    );
    let a = e
        .command(
            &room(),
            &anna(),
            cmd("!minutes template"),
            at(2026, 11, 2, 9, 2),
        )
        .await;
    for secret in ["wiki.test", "Kompost", "Tonne", "Ben", "Müll"] {
        assert!(!a.contains(secret), "{secret} in the template: {a}");
    }
    // The wiki got everything as always.
    let decisions = e.wiki.by_title("House plenum: Decisions").unwrap();
    assert!(
        decisions.text.contains("* Kompost kommt."),
        "{}",
        decisions.text
    );

    // The open task comes along to December's page, which is shared in full: what is
    // asked for in the chat there (the template) has December's own task, not the one
    // from the confidential meeting.
    e.tick(at(2026, 12, 3, 19, 0)).await;
    let december = e.wiki.by_title("House plenum 2026-12-06").expect("made");
    assert!(december.text.contains("Tonne kaufen"), "{}", december.text);
    edit_doc(e, "House plenum 2026-12-06", |t| {
        t.push_str("\n- [ ] Cara: Liste schreiben\n")
    });
    e.tick(at(2026, 12, 6, 19, 0)).await;
    assert!(e.chat.texts()[1].contains("wiki.test/doc/house-plenum-2026-12-06"));
    e.tick(at(2026, 12, 7, 9, 0)).await;
    e.tick(at(2026, 12, 7, 9, 1)).await;
    assert_eq!(e.chat.texts().len(), 2, "two starts, nothing else");
    let st = e.state.lock().await;
    let ps = &st.plenums["house"];
    assert!(ps.withheld_tasks.iter().any(|t| t.contains("Tonne kaufen")));
    let shared: Vec<&str> = (ps.open_tasks.iter())
        .filter(|t| protocol::may_share_task(&t.text, &ps.withheld_tasks))
        .map(|t| t.text.as_str())
        .collect();
    assert_eq!(shared, ["Cara: Liste schreiben"]);
}

#[tokio::test]
async fn link_only_shares_the_link_and_nothing_from_the_minutes() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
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
    e.tick(at(2026, 11, 1, 19, 0)).await;
    e.tick(at(2026, 11, 2, 9, 0)).await;
    e.tick(at(2026, 11, 2, 9, 1)).await;
    let texts = e.chat.texts();
    assert_eq!(
        texts,
        ["⏰ House plenum starts at 19:00. https://wiki.test/doc/house-plenum-2026-11-01"]
    );
    let st = e.state.lock().await;
    assert!(
        st.plenums["house"].meetings["house-series#2026-11-01"]
            .close
            .done
    );
    assert_eq!(st.plenums["house"].withheld_tasks, ["Ben: Tonne kaufen"]);
}

/// The setting is read when the message is sent: a change before the start reaches it, also
/// after a try that failed and a restart.
#[tokio::test]
async fn a_change_reaches_a_start_that_failed_and_holds_after_a_restart() {
    let mut t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    // The meeting starts while Matrix is down.
    *e.chat.fail.lock().unwrap() = true;
    e.tick(at(2026, 11, 1, 19, 0)).await;
    assert!(e.chat.texts().is_empty());
    // Before the next try someone makes it confidential: the meeting that is on.
    let a = e
        .command(
            &room(),
            &anna(),
            cmd("!minutes confidential"),
            at(2026, 11, 1, 19, 1),
        )
        .await;
    assert!(a.contains("Sunday, 1 November 2026"), "{a}");
    // (the failed try's message never arrived, but the bot cannot know: it says so)
    assert!(a.contains("in the chat already"), "{a}");

    restart(&mut t).await;
    let e = &t.engine;
    e.tick(at(2026, 11, 1, 19, 2)).await;
    let texts = e.chat.texts();
    assert_eq!(texts, ["⏰ House plenum started at 19:00."], "no link");
    e.tick(at(2026, 11, 1, 19, 3)).await;
    assert_eq!(e.chat.texts().len(), 1, "told once");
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
    let a = e
        .command(&room(), &anna(), cmd("!plenum"), at(2026, 10, 30, 9, 0))
        .await;
    assert!(
        a.contains("no link either") && !a.contains("2026-11-01"),
        "the page is not linked: {a}"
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
    e.tick(at(2026, 11, 1, 19, 0)).await;
    assert!(e.chat.texts()[0].contains("wiki.test/doc/finance-plenum-2026-11-01"));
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
        a.contains("In the chat: the page's link when the meeting starts; `!minutes template`"),
        "November in full: {a}"
    );

    // November is shared as always.
    e.tick(at(2026, 10, 29, 19, 0)).await;
    e.tick(at(2026, 11, 1, 19, 0)).await;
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
    // the extra meeting on the 6th at 10:00 shares only the link; the moved one starts on
    // the 7th, confidential
    e.tick(at(2026, 12, 6, 10, 0)).await;
    e.tick(at(2026, 12, 6, 19, 0)).await;
    e.tick(at(2026, 12, 7, 19, 0)).await;
    let texts = e.chat.texts();
    assert_eq!(texts.len(), 3, "{texts:?}");
    assert!(
        texts[1].contains("starts at 10:00") && texts[1].contains("wiki.test"),
        "{texts:?}"
    );
    assert_eq!(texts[2], "⏰ House plenum starts at 19:00.", "{texts:?}");
}
