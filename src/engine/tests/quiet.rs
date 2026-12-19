//! What the bot puts into a plenum's room by itself (docs/PLENUM-PAGES.md §5): one message
//! per meeting, that it starts. Everything else happens in the wiki, silently.

use super::*;

const NOVEMBER: &str = "house-series#2026-11-01";

/// A restart that keeps the homeserver (it knows the transactions it has seen).
async fn restart_with_room(t: &mut T) {
    let path = t._dir.path().join("state.json");
    let state = State::load(&path).await.unwrap();
    let old = &mut t.engine;
    let (wiki, chat) = (std::mem::take(&mut old.wiki), std::mem::take(&mut old.chat));
    let (plenums, tz, admins) = (old.plenums.clone(), old.tz, old.admins.clone());
    let minutes = old.minutes.clone();
    t.engine = Engine::new(plenums, tz, wiki, chat, admins, state, path);
    t.engine.minutes = minutes;
}

fn sent(e: &Engine<FakeWiki, FakeChat>) -> Vec<String> {
    e.chat.texts()
}

/// A meeting from its first topic to the weeks after its close: the page is made, filled,
/// closed and followed, the next page opens, and the room has had one message.
#[tokio::test]
async fn a_meetings_whole_life_puts_one_message_into_its_room() {
    let mut house = plenum("house", "House plenum", "!house:x");
    house.page_after_days = Some(1);
    let t = setup(vec![house]);
    let e = &t.engine;
    // a topic before the page is there: answered, since it was asked
    let a = e
        .command(&room(), &anna(), cmd("!top Bins"), at(2026, 10, 20, 12, 0))
        .await;
    assert!(a.contains("Noted"), "{a}");
    // the page opens: silently
    e.tick(at(2026, 10, 29, 19, 0)).await;
    assert!(e.wiki.by_title("House plenum 2026-11-01").is_some());
    assert!(e.wiki.by_title("House plenum: Template").is_some());
    assert_eq!(sent(e), Vec::<String>::new(), "a new page is no news");
    // the days and the minutes before the meeting: nothing (no reminder)
    for (d, h, m) in [(30, 9, 0), (31, 9, 0)] {
        e.tick(at(2026, 10, d, h, m)).await;
    }
    for (h, m) in [(9, 0), (18, 0), (18, 30), (18, 59)] {
        e.tick(at(2026, 11, 1, h, m)).await;
    }
    assert_eq!(sent(e), Vec::<String>::new());
    // it starts
    e.tick(at(2026, 11, 1, 19, 0)).await;
    assert_eq!(
        sent(e),
        ["⏰ House plenum starts at 19:00. https://wiki.test/doc/house-plenum-2026-11-01"]
    );
    let notice = e.chat.starts.lock().unwrap()[0].clone();
    assert_eq!(
        notice.html(),
        "⏰ <strong><a href=\"https://wiki.test/doc/house-plenum-2026-11-01\">House plenum</a></strong> starts at 19:00."
    );
    // the meeting: minutes are written on the page, with a decision and a task
    for m in [1, 2, 30] {
        e.tick(at(2026, 11, 1, 19, m)).await;
    }
    edit_doc(e, "House plenum 2026-11-01", |text| {
        // (the topic's own "Outcome" line, not the one in the page's help)
        *text = text.replacen(
            "\n**Outcome**",
            "\n**Outcome**\n\nDecision: a second yellow bin\n\n- [ ] Ben: ask the landlord",
            1,
        );
    });
    // its end, the close the morning after, the weeks after it, the next page
    for (d, h, m) in [(1, 21, 0), (2, 9, 0), (2, 9, 1), (2, 9, 2), (2, 9, 30)] {
        e.tick(at(2026, 11, d, h, m)).await;
    }
    let st = e.state.lock().await;
    assert!(st.plenums["house"].meetings[NOVEMBER].close.done);
    drop(st);
    let list = e.wiki.by_title("House plenum: Decisions").unwrap();
    assert!(list.text.contains("a second yellow bin"), "{}", list.text);
    // the result is on the page, and only there
    let boxed = ":::success\n**Result of the plenum**\n\n**Bins**\n\n- ✅ a second yellow bin\n:::";
    let page = e.wiki.by_title("House plenum 2026-11-01").unwrap().text;
    assert!(page.contains(boxed), "{page}");
    // someone corrects the minutes later: the wiki follows, the room hears nothing
    edit_doc(e, "House plenum 2026-11-01", |text| {
        *text = text.replace(
            "Decision: a second yellow bin",
            "Decision: two more yellow bins",
        );
    });
    for (d, h) in [(3, 9), (3, 11), (3, 13), (4, 9), (10, 9), (20, 9), (30, 9)] {
        e.tick(at(2026, 11, d, h, 0)).await;
    }
    let list = e.wiki.by_title("House plenum: Decisions").unwrap();
    assert!(list.text.contains("two more yellow bins"), "{}", list.text);
    let page = e.wiki.by_title("House plenum 2026-11-01").unwrap().text;
    assert!(
        page.contains(&boxed.replace("a second yellow bin", "two more yellow bins")),
        "{page}"
    );
    assert_eq!(page.matches(page::BOX_TITLE).count(), 1, "{page}");
    assert!(
        e.wiki.by_title("House plenum 2026-12-06").is_some(),
        "the next page is open"
    );
    assert_eq!(sent(e).len(), 1, "{:?}", sent(e));
    // nobody was written to in private either: nothing went wrong
    assert!(admin_notes(e).is_empty(), "{:?}", admin_notes(e));
    assert!(e.chat.dms.lock().unwrap().is_empty());
    // December starts: the second message, a month after the first
    e.tick(at(2026, 12, 6, 19, 0)).await;
    assert_eq!(sent(e).len(), 2);
    assert!(
        sent(e)[1].contains("house-plenum-2026-12-06"),
        "{:?}",
        sent(e)
    );
}

/// A homeserver that fails, an answer that is lost and a restart in between: the start is
/// still told once.
#[tokio::test]
async fn the_start_is_told_once_whatever_fails() {
    let mut t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    t.engine.tick(at(2026, 10, 29, 19, 0)).await;
    // the homeserver is down at the start: reported, tried again
    *t.engine.chat.fail.lock().unwrap() = true;
    let report = t.engine.tick(at(2026, 11, 1, 19, 0)).await;
    assert!(
        report
            .failed
            .iter()
            .any(|f| f.contains("The start's message")),
        "{report:?}"
    );
    assert!(sent(&t.engine).is_empty());
    *t.engine.chat.fail.lock().unwrap() = false;
    t.engine.tick(at(2026, 11, 1, 19, 2)).await;
    assert_eq!(
        sent(&t.engine),
        ["⏰ House plenum started at 19:00. https://wiki.test/doc/house-plenum-2026-11-01"]
    );
    // the message went out, but the bot never learnt it (a crash before the save): the
    // same transaction again, which the homeserver shows once
    {
        let mut st = t.engine.state.lock().await;
        let m = st.plenums.get_mut("house").unwrap();
        m.meetings.get_mut(NOVEMBER).unwrap().started.done = false;
        t.engine.save(&st).await.unwrap();
    }
    restart_with_room(&mut t).await;
    t.engine.tick(at(2026, 11, 1, 19, 3)).await;
    t.engine.tick(at(2026, 11, 1, 19, 4)).await;
    assert_eq!(sent(&t.engine).len(), 1);
    let st = t.engine.state.lock().await;
    assert!(st.plenums["house"].meetings[NOVEMBER].started.done);
    drop(st);
    // and nothing more for the rest of the meeting, nor after another restart
    restart_with_room(&mut t).await;
    for (h, m) in [(19, 30), (20, 59), (21, 0), (23, 0)] {
        t.engine.tick(at(2026, 11, 1, h, m)).await;
    }
    assert_eq!(sent(&t.engine).len(), 1);
}

/// A start the bot was not there for is not told later: "it started" long after is no news.
#[tokio::test]
async fn a_start_the_bot_missed_is_left_out() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    // down from before the start until a quarter past
    e.tick(at(2026, 11, 1, 19, 15)).await;
    e.tick(at(2026, 11, 1, 19, 16)).await;
    assert!(sent(e).is_empty());
    let st = e.state.lock().await;
    let m = &st.plenums["house"].meetings[NOVEMBER];
    assert!(m.started.done && m.started.txn.is_none());
    drop(st);
    // within the first minutes it still is news
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    e.tick(at(2026, 11, 1, 19, 9)).await;
    assert_eq!(sent(e).len(), 1);
    assert!(sent(e)[0].contains("started at 19:00"), "{:?}", sent(e));
}

/// The message needs no wiki when the page is there; without a page it waits a few minutes
/// for one and then goes out without the link.
#[tokio::test]
async fn the_start_does_not_wait_for_the_wiki_and_only_briefly_for_the_page() {
    // the wiki is down at the start: the page's address is known
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    *e.wiki.fail.lock().unwrap() = true;
    e.tick(at(2026, 11, 1, 19, 0)).await;
    assert_eq!(sent(e).len(), 1, "{:?}", sent(e));
    // the wiki was down since before the page was made: no page, no message; when it comes
    // back within the first minutes, the message does too
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    *e.wiki.fail.lock().unwrap() = true;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    e.tick(at(2026, 11, 1, 19, 0)).await;
    assert!(sent(e).is_empty());
    *e.wiki.fail.lock().unwrap() = false;
    e.tick(at(2026, 11, 1, 19, 5)).await;
    assert_eq!(sent(e).len(), 1);
    assert!(
        sent(e)[0].contains("house-plenum-2026-11-01"),
        "{:?}",
        sent(e)
    );
    // still down five minutes in: the start is told without a link, once, and nothing is
    // sent when the page is made later
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    *e.wiki.fail.lock().unwrap() = true;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    for min in 0..=6 {
        e.tick(at(2026, 11, 1, 19, min)).await;
    }
    assert_eq!(sent(e), ["⏰ House plenum started at 19:00."]);
    *e.wiki.fail.lock().unwrap() = false;
    for min in 7..=40 {
        e.tick(at(2026, 11, 1, 19, min)).await;
    }
    assert!(e.wiki.by_title("House plenum 2026-11-01").is_some());
    assert_eq!(sent(e).len(), 1);
    // the bot itself back only long after the start: left out
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    e.tick(at(2026, 11, 1, 19, 30)).await;
    e.tick(at(2026, 11, 1, 19, 31)).await;
    assert!(sent(e).is_empty());
}

/// A confidential meeting's start is told like any other, without the link to its page.
#[tokio::test]
async fn a_confidential_meeting_starts_without_a_link() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    let a = e
        .command(
            &room(),
            &anna(),
            cmd("!minutes confidential"),
            at(2026, 10, 20, 12, 0),
        )
        .await;
    assert!(a.contains("🔒"), "{a}");
    e.tick(at(2026, 10, 29, 19, 0)).await;
    e.tick(at(2026, 11, 1, 19, 0)).await;
    assert_eq!(sent(e), ["⏰ House plenum starts at 19:00."]);
    let notice = e.chat.starts.lock().unwrap()[0].clone();
    assert_eq!(
        notice.html(),
        "⏰ <strong>House plenum</strong> starts at 19:00."
    );
    assert_eq!(notice.page, None);
    // a plenum that is confidential by its configuration: the same
    let mut finance = finance();
    finance.publication = Publication::Confidential;
    let t = setup(vec![finance]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    e.tick(at(2026, 11, 1, 19, 0)).await;
    assert_eq!(sent(e), ["⏰ Finance plenum starts at 19:00."]);
}

/// A meeting that moves is told when it really starts; one that is cancelled is not told,
/// and neither change is said in the room.
#[tokio::test]
async fn a_moved_meeting_is_told_at_its_new_start_and_a_cancelled_one_never() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    // moved by a day
    calendar(
        e,
        "house",
        |l| {
            for o in l.iter_mut().filter(|o| o.id == NOVEMBER) {
                *o = occ(NOVEMBER, "2026-11-02 20:00");
            }
        },
        at(2026, 10, 30, 9, 0),
    )
    .await;
    e.tick(at(2026, 10, 30, 9, 0)).await;
    assert!(
        e.wiki.by_title("House plenum 2026-11-02").is_some(),
        "the page follows"
    );
    e.tick(at(2026, 11, 1, 19, 0)).await;
    assert!(sent(e).is_empty(), "not at the old start");
    e.tick(at(2026, 11, 2, 20, 0)).await;
    assert_eq!(sent(e).len(), 1);
    assert!(sent(e)[0].contains("starts at 20:00"), "{:?}", sent(e));
    // December is cancelled after its page was made
    e.tick(at(2026, 12, 3, 19, 0)).await;
    calendar(
        e,
        "house",
        |l| l.retain(|o| o.id != "house-series#2026-12-06"),
        at(2026, 12, 4, 9, 0),
    )
    .await;
    for (d, h) in [(4, 9), (6, 19), (6, 20), (7, 9)] {
        e.tick(at(2026, 12, d, h, 0)).await;
    }
    assert_eq!(sent(e).len(), 1);
}

/// After the update: a meeting whose reminder the version before sent (the same words) gets
/// no second message at its start.
#[tokio::test]
async fn a_meeting_reminded_by_the_version_before_is_not_told_again() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    {
        let mut st = e.state.lock().await;
        let m = st.plenums.get_mut("house").unwrap();
        let m = m.meetings.get_mut(NOVEMBER).unwrap();
        m.remind.txn = Some("plenum-old".into());
        m.remind.done = true;
    }
    e.tick(at(2026, 11, 1, 19, 0)).await;
    assert!(sent(e).is_empty());
    // one the version before left out (it was set to quiet: no transaction) is told
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    {
        let mut st = e.state.lock().await;
        let m = st.plenums.get_mut("house").unwrap();
        m.meetings.get_mut(NOVEMBER).unwrap().remind.done = true;
    }
    e.tick(at(2026, 11, 1, 19, 0)).await;
    assert_eq!(sent(e).len(), 1);
}

/// A state file from before this version reads as it is, and this version's reads for the
/// one before (a rollback): the new step is a field with a default.
#[tokio::test]
async fn the_state_reads_across_the_update_both_ways() {
    let old = r#"{"doc_id":"d1","created":true,"announce":{"txn":"a","done":true},
        "remind":{"txn":null,"done":false},"link":{"event":"$e","text":"t","edits":0}}"#;
    let m: Meeting = serde_json::from_str(old).unwrap();
    assert!(!m.started.done && m.started.txn.is_none());
    assert!(m.announce.done && m.link.is_some());
    let json = serde_json::to_value(&m).unwrap();
    assert_eq!(
        json["announce"]["done"], true,
        "kept for the version before"
    );
    assert_eq!(json["started"]["done"], false);
}

/// Commands are answered where they are asked, and only there: the answer is the command's
/// result, never a message of its own.
#[tokio::test]
async fn commands_are_answered_and_send_nothing_besides() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    let now = at(2026, 11, 1, 21, 30);
    e.tick(at(2026, 11, 1, 19, 0)).await;
    assert_eq!(sent(e).len(), 1);
    for (text, has) in [
        ("!plenum", "House plenum"),
        ("!plenum help", "one message here"),
        ("!top Coffee", "page"),
        ("!plenum settings", "page_after"),
        ("!minutes link", "🔗"),
        ("!minutes done", "closed in a moment"),
    ] {
        let a = e.command(&room(), &anna(), cmd(text), now).await;
        assert!(a.contains(has), "{text}: {a}");
    }
    e.tick(at(2026, 11, 1, 21, 31)).await;
    e.tick(at(2026, 11, 1, 21, 32)).await;
    assert!(
        e.state.lock().await.plenums["house"].meetings[NOVEMBER]
            .close
            .done
    );
    assert_eq!(sent(e).len(), 1, "{:?}", sent(e));
    // a setting changed from an admin's own chat is not announced in the room
    let dm: OwnedRoomId = "!dm:x".try_into().unwrap();
    let a = e
        .command_in(
            &dm,
            &admin(),
            crate::commands::parse_for("!plenum set house page_after 2", &["house"]).unwrap(),
            now,
            Scope::AdminDm,
        )
        .await;
    assert!(a.contains("changed"), "{a}");
    assert_eq!(sent(e).len(), 1);
}
