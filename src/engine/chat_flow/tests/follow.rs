//! A closed meeting's page stays its minutes (`engine/follow.rs`, PLENUM-PAGES.md §15): the
//! plenum's lists and the result box follow what the page says later. The room hears nothing
//! of it, as it heard nothing of the close.

use super::*;

const PAGE: &str = "House plenum 2026-11-15";

/// A meeting written on its page and closed on 16 November at 09:01, without a word in the
/// room.
async fn closed_from_the_wiki(e: &Engine<FakeWiki, FakeChat>) {
    pages_made(e).await;
    top(e, "Bins", at(2026, 11, 13, 10, 0)).await;
    edit_page(e, PAGE, |t| {
        *t = t.replacen("\n**Outcome**", "\n**Outcome**\n\nyellow ones\n\nDecision: We buy yellow bins.\n\n- [ ] @[Ben Berg](mention://m1/user/u1): order them", 1);
    });
    e.tick(at(2026, 11, 16, 9, 0)).await;
    e.tick(at(2026, 11, 16, 9, 1)).await;
    assert!(closed(e, NOV15));
    assert!(quiet(e), "{:?}", e.chat.texts());
}

/// Nothing went into the room, and the admins were told nothing: following is the wiki's
/// business alone.
fn said_nothing(e: &Engine<FakeWiki, FakeChat>) -> bool {
    quiet(e) && admin_notes(e).is_empty() && e.chat.dms.lock().unwrap().is_empty()
}

/// A tick every minute of 16 November from `from` to `to` (hour, minute); none may fail.
async fn minutes_pass(e: &Engine<FakeWiki, FakeChat>, from: (u32, u32), to: (u32, u32)) {
    for m in from.0 * 60 + from.1..=to.0 * 60 + to.1 {
        let report = e.tick(at(2026, 11, 16, m / 60, m % 60)).await;
        assert!(report.failed.is_empty(), "{:?}", report.failed);
        assert!(report.unavailable.is_empty(), "{:?}", report.unavailable);
    }
}

/// The page with the decision of its topic changed, as a person does it (the box at the top
/// is the bot's and left alone).
fn decided(page: &str, from: &str, to: &str) -> String {
    let (old, new) = (
        format!("Decision: We buy {from} bins."),
        format!("Decision: We buy {to} bins."),
    );
    assert!(page.contains(&old), "{page}");
    page.replacen(&old, &new, 1)
}

fn page(e: &Engine<FakeWiki, FakeChat>) -> String {
    e.wiki.by_title(PAGE).unwrap().text
}

fn tasks_of(e: &Engine<FakeWiki, FakeChat>) -> Vec<String> {
    open_tasks(&e.state.try_lock().unwrap())
}

fn decision_list(e: &Engine<FakeWiki, FakeChat>) -> String {
    e.wiki.by_title("House plenum: Decisions").unwrap().text
}

#[tokio::test]
async fn a_closed_page_changed_in_the_wiki_is_followed_by_the_lists_and_the_box_in_silence() {
    let t = setup(vec![plenum("house", "House plenum", ROOM)]);
    let e = &t.engine;
    closed_from_the_wiki(e).await;
    assert!(decisions_of(e).iter().any(|d| d.contains("yellow bins")));

    // nobody changes the page: nothing is written
    let before = page(e);
    let list_before = decision_list(e);
    minutes_pass(e, (9, 2), (9, 59)).await;
    assert_eq!(page(e), before);
    assert_eq!(decision_list(e), list_before);

    // someone corrects the decision and adds a task, an hour after the close
    edit_page(e, PAGE, |t| {
        *t = decided(t, "yellow", "green");
        *t = t.replacen(
            "): order them",
            "): order them\n- [ ] Anna: pay the bill",
            1,
        );
    });
    // seen, but people may still be writing: not followed yet
    minutes_pass(e, (10, 0), (10, 50)).await;
    assert_eq!(decision_list(e), list_before);
    assert!(decisions_of(e).iter().any(|d| d.contains("yellow bins")));

    // the page has said the same for an hour: the wiki follows it, and nobody is told
    minutes_pass(e, (10, 51), (11, 10)).await;
    assert!(said_nothing(e), "{:?}", e.chat.texts());
    // the lists
    let decisions = decisions_of(e);
    assert!(
        decisions.iter().any(|d| d.contains("green bins"))
            && !decisions.iter().any(|d| d.contains("yellow bins")),
        "{decisions:?}"
    );
    assert_eq!(decisions.len(), 1, "{decisions:?}");
    let tasks = tasks_of(e);
    assert!(
        tasks.iter().any(|t| t.contains("pay the bill")),
        "{tasks:?}"
    );
    assert!(tasks.iter().any(|t| t.contains("order them")), "{tasks:?}");
    let list = decision_list(e);
    // (the time the changed page was first seen)
    assert!(list.contains("(updated 16 Nov 2026, 10:01)"), "{list}");
    assert!(list.contains("We buy green bins."), "{list}");
    // the box at the top and the page's note
    let now = page(e);
    let top = &now[page::box_range(&now).unwrap()];
    assert!(
        top.contains("green bins") && !top.contains("yellow"),
        "{top}"
    );
    assert!(
        !top.contains("pay the bill"),
        "a task is no decision: {top}"
    );
    // (no line about a message in Matrix: there is none)
    assert!(!now.contains("📤") && !now.contains("in Matrix"), "{now}");

    // the bot's own writes to the page do not make it follow again
    minutes_pass(e, (11, 11), (13, 30)).await;
    assert_eq!(page(e), now);
    assert_eq!(decision_list(e).matches("(updated").count(), 1);
    assert_eq!(decisions_of(e).len(), 1);
    assert!(said_nothing(e), "{:?}", e.chat.texts());
}

#[tokio::test]
async fn a_change_taken_back_within_the_hour_changes_nothing() {
    let t = setup(vec![plenum("house", "House plenum", ROOM)]);
    let e = &t.engine;
    closed_from_the_wiki(e).await;
    minutes_pass(e, (9, 2), (11, 0)).await;
    let before = (page(e), decision_list(e), decisions_of(e), tasks_of(e));
    edit_page(e, PAGE, |t| *t = decided(t, "yellow", "green"));
    minutes_pass(e, (11, 1), (11, 40)).await;
    edit_page(e, PAGE, |t| *t = decided(t, "green", "yellow"));
    minutes_pass(e, (11, 41), (14, 0)).await;
    assert_eq!(
        (page(e), decision_list(e), decisions_of(e), tasks_of(e)),
        before
    );
    assert!(said_nothing(e), "{:?}", e.chat.texts());
}

#[tokio::test]
async fn people_still_writing_put_the_following_off_and_are_followed_once() {
    let t = setup(vec![plenum("house", "House plenum", ROOM)]);
    let e = &t.engine;
    closed_from_the_wiki(e).await;
    edit_page(e, PAGE, |t| *t = decided(t, "yellow", "green"));
    minutes_pass(e, (9, 2), (9, 50)).await;
    edit_page(e, PAGE, |t| *t = decided(t, "green", "blue"));
    minutes_pass(e, (9, 51), (10, 40)).await;
    // the page was changed again: nothing followed yet
    assert!(
        !decision_list(e).contains("(updated"),
        "{}",
        decision_list(e)
    );
    assert!(decisions_of(e).iter().any(|d| d.contains("yellow bins")));
    minutes_pass(e, (10, 41), (11, 30)).await;
    let decisions = decisions_of(e);
    assert!(
        decisions.len() == 1 && decisions[0].contains("blue bins"),
        "{decisions:?}"
    );
    let list = decision_list(e);
    assert_eq!(list.matches("(updated").count(), 1, "{list}");
    assert!(
        list.contains("blue bins") && !list.contains("green bins"),
        "{list}"
    );
    assert!(said_nothing(e), "{:?}", e.chat.texts());
}

#[tokio::test]
async fn a_task_ticked_on_the_closed_page_is_open_no_more() {
    let t = setup(vec![plenum("house", "House plenum", ROOM)]);
    let e = &t.engine;
    closed_from_the_wiki(e).await;
    assert!(tasks_of(e).iter().any(|t| t.contains("order them")));
    edit_page(e, PAGE, |t| {
        *t = t.replacen("- [ ] @[Ben Berg]", "- [x] @[Ben Berg]", 1)
    });
    minutes_pass(e, (9, 2), (10, 40)).await;
    assert!(tasks_of(e).is_empty(), "{:?}", tasks_of(e));
    // the decision did not change: no block in the decision list
    assert!(!decision_list(e).contains("(updated"));
    assert_eq!(decisions_of(e).len(), 1);
    assert!(said_nothing(e), "{:?}", e.chat.texts());
}

/// Following a page needs no room: with the homeserver down no tick fails, the wiki follows
/// the page all the same, and nothing is made up for once the homeserver is back.
#[tokio::test]
async fn a_homeserver_that_is_down_holds_up_no_following_and_nothing_is_sent_later() {
    let t = setup(vec![plenum("house", "House plenum", ROOM)]);
    let e = &t.engine;
    closed_from_the_wiki(e).await;
    minutes_pass(e, (9, 2), (9, 59)).await;
    edit_page(e, PAGE, |t| *t = decided(t, "yellow", "green"));
    minutes_pass(e, (10, 0), (10, 55)).await;
    // the homeserver is down when the page is followed
    *e.chat.fail.lock().unwrap() = true;
    minutes_pass(e, (10, 56), (11, 10)).await;
    assert!(decisions_of(e).iter().any(|d| d.contains("green bins")));
    let now = page(e);
    assert!(now[page::box_range(&now).unwrap()].contains("green bins"));
    *e.chat.fail.lock().unwrap() = false;
    minutes_pass(e, (11, 11), (12, 0)).await;
    assert!(said_nothing(e), "{:?}", e.chat.texts());
    // nothing twice
    assert_eq!(decisions_of(e).len(), 1, "{:?}", decisions_of(e));
    assert_eq!(decision_list(e).matches("(updated").count(), 1);
    assert_eq!(page(e), now);
}

#[tokio::test]
async fn a_box_people_changed_stays_theirs_while_the_lists_follow_the_page() {
    let t = setup(vec![plenum("house", "House plenum", ROOM)]);
    let e = &t.engine;
    closed_from_the_wiki(e).await;
    edit_page(e, PAGE, |t| {
        *t = t.replacen("- ✅ We buy yellow bins.", "- ✅ yellow, as Cara said", 1);
        *t = t.replacen(
            "Decision: We buy yellow bins.",
            "Decision: We buy green bins.",
            1,
        );
    });
    minutes_pass(e, (9, 2), (10, 40)).await;
    let now = page(e);
    assert!(now.contains("- ✅ yellow, as Cara said"), "{now}");
    assert_eq!(now.matches(page::BOX_TITLE).count(), 1, "{now}");
    assert!(decisions_of(e).iter().any(|d| d.contains("green bins")));
    assert!(decision_list(e).contains("We buy green bins."));
    // the room hears nothing; the admins are told once that the box is not kept up
    assert!(quiet(e), "{:?}", e.chat.texts());
    let notes = admin_notes(e);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("someone changed it"), "{notes:?}");
    // and it stays theirs, whatever the page says later
    edit_page(e, PAGE, |t| *t = decided(t, "green", "blue"));
    minutes_pass(e, (10, 41), (12, 30)).await;
    assert!(page(e).contains("- ✅ yellow, as Cara said"));
    assert!(decisions_of(e).iter().any(|d| d.contains("blue bins")));
    assert_eq!(admin_notes(e).len(), 1);
}

#[tokio::test]
async fn a_page_closed_by_a_version_before_is_followed_from_how_it_reads_at_the_first_check() {
    let t = setup(vec![plenum("house", "House plenum", ROOM)]);
    let e = &t.engine;
    closed_from_the_wiki(e).await;
    // as the version before (`b320999`) saved its close: only the fields it had; nothing
    // about the page after its close or the box it wrote. The page changed since without
    // anything following.
    {
        let mut st = e.state.lock().await;
        let c = &mut st
            .plenums
            .get_mut("house")
            .unwrap()
            .meetings
            .get_mut(NOV15)
            .unwrap()
            .close;
        let was = std::mem::take(c);
        *c = crate::state::Close {
            requested: was.requested,
            decisions_saved: was.decisions_saved,
            tasks_carried: was.tasks_carried,
            topics_read: was.topics_read,
            result_box: was.result_box,
            box_attempts: was.box_attempts,
            summary: was.summary,
            done: was.done,
            wait_checked: was.wait_checked,
            nudge: was.nudge,
            ..Default::default()
        };
    }
    let box_before = {
        let p = page(e);
        p[page::box_range(&p).unwrap()].to_owned()
    };
    edit_page(e, PAGE, |t| *t = decided(t, "yellow", "green"));
    // what the lists have is not known: nothing is changed on a guess
    minutes_pass(e, (9, 2), (11, 30)).await;
    assert!(!decision_list(e).contains("(updated"));
    assert!(decisions_of(e).iter().any(|d| d.contains("yellow bins")));
    // a change from then on is followed by the lists; the box is not one the bot knows it
    // wrote: it is not touched
    edit_page(e, PAGE, |t| *t = decided(t, "green", "blue"));
    minutes_pass(e, (11, 31), (13, 0)).await;
    // (the overview has what the page says now, and not, beside it, the decision the lists
    // had from before the first check)
    let decisions = decisions_of(e);
    assert_eq!(decisions.len(), 1, "{decisions:?}");
    assert!(decisions[0].contains("blue bins"), "{decisions:?}");
    assert_eq!(decision_list(e).matches("(updated").count(), 1);
    let now = page(e);
    assert_eq!(now[page::box_range(&now).unwrap()], box_before);
    assert!(!now.contains("updated on") && !now.contains("📤"), "{now}");
    assert!(said_nothing(e), "{:?}", e.chat.texts());
}

#[tokio::test]
async fn an_archived_page_is_left_alone_and_a_page_is_not_followed_for_ever() {
    let t = setup(vec![plenum("house", "House plenum", ROOM)]);
    let e = &t.engine;
    closed_from_the_wiki(e).await;
    minutes_pass(e, (9, 2), (10, 30)).await;
    let id = e.wiki.by_title(PAGE).unwrap().id;
    let archive = |on: bool| {
        let mut docs = e.wiki.docs.lock().unwrap();
        let (d, _) = docs.iter_mut().find(|(d, _)| d.id == id).unwrap();
        d.archived = on;
    };
    edit_page(e, PAGE, |t| *t = decided(t, "yellow", "green"));
    archive(true);
    minutes_pass(e, (10, 31), (12, 30)).await;
    assert!(decisions_of(e).iter().any(|d| d.contains("yellow bins")));
    assert!(!decision_list(e).contains("(updated"));
    // back again: followed
    archive(false);
    minutes_pass(e, (12, 31), (14, 0)).await;
    assert!(decisions_of(e).iter().any(|d| d.contains("green bins")));
    assert_eq!(decision_list(e).matches("(updated").count(), 1);

    // five weeks later the page is read once a day: a change is still followed, a day at
    // the latest after it was made, and then as any change (once it has settled)
    let reads = |e: &Engine<FakeWiki, FakeChat>| {
        (e.wiki.reads.lock().unwrap().iter())
            .filter(|r| **r == id)
            .count()
    };
    let day = |d: u32| async move {
        for hour in 0..24 {
            for min in 0..60 {
                e.tick(at(2026, 12, d, hour, min)).await;
            }
        }
    };
    day(21).await;
    let before = reads(e);
    day(22).await;
    assert_eq!(reads(e), before + 1, "a quiet page: one read a day");
    edit_page(e, PAGE, |t| *t = decided(t, "green", "blue"));
    day(23).await;
    assert_eq!(decision_list(e).matches("(updated").count(), 2);
    assert!(decisions_of(e).iter().any(|d| d.contains("blue bins")));
    assert!(page(e).contains("- ✅ We buy blue bins."), "{}", page(e));
    assert!(said_nothing(e), "{:?}", e.chat.texts());
    // followed, the page is watched closely again for a while; then once a day again
    let before = reads(e);
    day(24).await;
    assert!(reads(e) > before + 24, "{}", reads(e) - before);
}

#[tokio::test]
async fn with_chat_minutes_off_a_closed_page_is_followed_in_the_wiki_alone_too() {
    // minutes not taken from the chat: the close and what follows it are as quiet
    let mut t = setup(vec![plenum("house", "House plenum", ROOM)]);
    t.engine.minutes.from_chat = false;
    let e = &t.engine;
    pages_made(e).await;
    edit_page(e, PAGE, |t| t.push_str("\nDecision: We buy yellow bins.\n"));
    e.tick(at(2026, 11, 16, 9, 0)).await;
    e.tick(at(2026, 11, 16, 9, 1)).await;
    assert!(closed(e, NOV15));
    assert!(said_nothing(e), "{:?}", e.chat.texts());
    assert_eq!(decisions_of(e), ["We buy yellow bins."]);
    edit_page(e, PAGE, |t| {
        *t = t.replacen(
            "Decision: We buy yellow bins.",
            "Decision: We buy green bins.",
            1,
        )
    });
    minutes_pass(e, (9, 2), (10, 40)).await;
    assert_eq!(decisions_of(e), ["We buy green bins."]);
    let list = decision_list(e);
    assert!(
        list.contains("(updated 16 Nov 2026, ") && list.contains("We buy green bins."),
        "{list}"
    );
    let now = page(e);
    let top = &now[page::box_range(&now).unwrap()];
    assert!(
        top.contains("green bins") && !top.contains("yellow"),
        "{top}"
    );
    assert!(!now.contains("📤") && !now.contains("in Matrix"), "{now}");
    assert!(said_nothing(e), "{:?}", e.chat.texts());
}

#[tokio::test]
async fn a_page_with_chat_minutes_follows_its_own_text_beside_them() {
    // closed with nothing on it, then minutes from the chat (their section on the page)
    let t = late_minutes_changed_in_the_wiki(|_, _| {}).await;
    let e = &t.engine;
    let chat = decisions_of(e);
    assert_eq!(chat.len(), 1, "{chat:?}");
    // someone writes a decision of the page's own, outside the section
    edit_page(e, PAGE, |t| {
        t.push_str("\n\nDecision: The cellar gets a lock.\n")
    });
    minutes_pass(e, (12, 1), (13, 40)).await;
    let decisions = decisions_of(e);
    assert_eq!(decisions.len(), 2, "{decisions:?}");
    assert!(decisions.iter().any(|d| d.contains("cellar gets a lock")));
    assert!(decisions.contains(&chat[0]));
    let list = decision_list(e);
    assert!(list.contains("(page updated 16 Nov 2026, "), "{list}");
    // the section is as it was, and the room has heard of none of it
    assert!(!filing_of(e, NOV15).ahead);
    assert!(nov15_body(e).contains("Beschluss: Räder ohne Schild"));
    assert!(said_nothing(e), "{:?}", e.chat.texts());
}

#[tokio::test]
async fn a_later_meeting_kept_from_the_chat_changes_nothing_of_a_page_nobody_changed() {
    // what the bot would write for a page depends on more than the page (the tasks later
    // meetings keep from the chat, the settings, how the bot writes it): only a change of
    // the page itself is followed
    let t = setup(vec![plenum("house", "House plenum", ROOM)]);
    let e = &t.engine;
    closed_from_the_wiki(e).await;
    minutes_pass(e, (9, 2), (11, 0)).await;
    // the next meeting is shared as a link only; its page carries the task on, so its
    // close keeps the task from the chat
    e.tick(at(2026, 11, 28, 19, 0)).await;
    let cmd = crate::commands::parse_for("!minutes link", &[]).unwrap();
    let a = e
        .command(&room(), &person("Anna"), cmd, at(2026, 11, 29, 9, 0))
        .await;
    assert!(a.starts_with("🔗"), "{a}");
    edit_page(e, "House plenum 2026-12-01", |t| {
        assert!(t.contains("order them"), "{t}");
        t.push_str("\n\nDecision: The cellar gets a lock.\n");
    });
    e.tick(at(2026, 12, 2, 9, 0)).await;
    e.tick(at(2026, 12, 2, 9, 1)).await;
    assert!(closed(e, "house#2026-12-01"));
    {
        let st = e.state.try_lock().unwrap();
        let withheld = &st.plenums["house"].withheld_tasks;
        assert!(
            withheld.iter().any(|t| t.contains("order them")),
            "{withheld:?}"
        );
    }
    let before = (page(e), decision_list(e), decisions_of(e));
    for hour in 9..13 {
        for min in 0..60 {
            let report = e.tick(at(2026, 12, 2, hour, min)).await;
            assert!(report.failed.is_empty(), "{:?}", report.failed);
        }
    }
    assert_eq!((page(e), decision_list(e), decisions_of(e)), before);
    assert!(said_nothing(e), "{:?}", e.chat.texts());
}

#[tokio::test]
async fn a_change_of_the_settings_alone_rewrites_nothing_of_the_past() {
    // chat minutes switched off a week after the close: a page nobody changed, and what the
    // lists have of it, stay as they are
    let mut t = setup(vec![plenum("house", "House plenum", ROOM)]);
    closed_from_the_wiki(&t.engine).await;
    minutes_pass(&t.engine, (9, 2), (11, 0)).await;
    t.engine.minutes.from_chat = false;
    let e = &t.engine;
    let before = page(e);
    let list_before = decision_list(e);
    for hour in 9..13 {
        for min in 0..60 {
            let report = e.tick(at(2026, 11, 23, hour, min)).await;
            assert!(report.failed.is_empty(), "{:?}", report.failed);
        }
    }
    assert_eq!(page(e), before);
    assert_eq!(decision_list(e), list_before);
    // a change of the page is followed
    edit_page(e, PAGE, |t| *t = decided(t, "yellow", "green"));
    for hour in 13..16 {
        for min in 0..60 {
            e.tick(at(2026, 11, 23, hour, min)).await;
        }
    }
    let decisions = decisions_of(e);
    assert!(
        decisions.len() == 1 && decisions[0].contains("green bins"),
        "{decisions:?}"
    );
    assert!(said_nothing(e), "{:?}", e.chat.texts());
}

#[tokio::test]
async fn a_task_ticked_on_the_closed_page_after_the_next_close_is_open_no_more() {
    // the next meeting carried the task on and closed: the plenum's open tasks have it as
    // that page does, "(since 15 Nov 2026)"; ticked on its first page, it is done all the same
    let t = setup(vec![plenum("house", "House plenum", ROOM)]);
    let e = &t.engine;
    closed_from_the_wiki(e).await;
    minutes_pass(e, (9, 2), (11, 0)).await;
    e.tick(at(2026, 11, 28, 19, 0)).await;
    edit_page(e, "House plenum 2026-12-01", |t| {
        assert!(t.contains("order them"), "{t}");
        t.push_str("\n\nDecision: The cellar gets a lock.\n");
    });
    e.tick(at(2026, 12, 2, 9, 0)).await;
    e.tick(at(2026, 12, 2, 9, 1)).await;
    assert!(closed(e, "house#2026-12-01"));
    let open = tasks_of(e);
    assert!(
        open.len() == 1 && open[0].contains("order them (since 15 Nov 2026)"),
        "{open:?}"
    );
    edit_page(e, PAGE, |t| {
        *t = t.replacen("- [ ] @[Ben Berg]", "- [x] @[Ben Berg]", 1)
    });
    for hour in 10..13 {
        for min in 0..60 {
            let report = e.tick(at(2026, 12, 3, hour, min)).await;
            assert!(report.failed.is_empty(), "{:?}", report.failed);
        }
    }
    assert!(tasks_of(e).is_empty(), "{:?}", tasks_of(e));
}

#[tokio::test]
async fn a_restart_after_the_decision_lists_block_writes_nothing_twice() {
    let mut t = setup(vec![plenum("house", "House plenum", ROOM)]);
    closed_from_the_wiki(&t.engine).await;
    minutes_pass(&t.engine, (9, 2), (9, 59)).await;
    edit_page(&t.engine, PAGE, |t| *t = decided(t, "yellow", "green"));
    minutes_pass(&t.engine, (10, 0), (10, 50)).await;
    // the block goes into the decision list, then the bot stops before it saves anything
    let settings = crate::state::settings_path(&t.dir.path().join("state.json"));
    *t.engine.wiki.block_after_append.lock().unwrap() = Some(settings.clone());
    let mut min = 10 * 60 + 51;
    let mut failed = Vec::new();
    while !decision_list(&t.engine).contains("(updated") {
        assert!(min < 11 * 60 + 30, "followed by 11:30");
        let report = t.engine.tick(at(2026, 11, 16, min / 60, min % 60)).await;
        failed.extend(report.failed);
        min += 1;
    }
    assert!(!failed.is_empty(), "the save after the block failed");
    std::fs::remove_dir(&settings).unwrap();
    restart(&mut t).await;
    let e = &t.engine;
    for m in min..13 * 60 {
        e.tick(at(2026, 11, 16, m / 60, m % 60)).await;
    }
    assert_eq!(
        decision_list(e).matches("(updated").count(),
        1,
        "{}",
        decision_list(e)
    );
    let decisions = decisions_of(e);
    assert!(
        decisions.len() == 1 && decisions[0].contains("green bins"),
        "{decisions:?}"
    );
    let now = page(e);
    assert_eq!(now.matches(page::BOX_TITLE).count(), 1, "{now}");
    assert!(now[page::box_range(&now).unwrap()].contains("green bins"));
    assert!(said_nothing(e), "{:?}", e.chat.texts());
}

#[tokio::test]
async fn a_page_written_the_way_the_house_writes_minutes_closes_with_its_results() {
    let t = setup(vec![plenum("house", "House plenum", ROOM)]);
    let e = &t.engine;
    pages_made(e).await;
    top(
        e,
        "Bins\nThe yellow one is full by Thursday.",
        at(2026, 11, 13, 10, 0),
    )
    .await;
    top(e, "Garden party", at(2026, 11, 13, 10, 1)).await;
    top(e, "Tool shelf", at(2026, 11, 13, 10, 2)).await;
    // each topic as the bot writes it: what it is about, then the result's label, empty
    let made = page(e);
    assert!(
        made.contains("### Bins\n\n**From:** Anna (from the chat)\n\n**Background**\n\nThe yellow one is full by Thursday.\n\n**Outcome**"),
        "{made}"
    );
    assert_eq!(made.matches("\n**Outcome**").count(), 3, "{made}");
    // at the plenum: a line for each result below "Outcome", with words and markers
    edit_page(e, PAGE, |t| {
        *t = t
            .replacen(
                "\n**Outcome**",
                "\n**Outcome**\n\n✅ Approved: We buy a second yellow bin.\n\n➡️ ToDo: Ben orders the bin\n\n**Open questions**\n\n- Where does it stand?",
                1,
            )
            .replacen(
                "### Garden party\n\n**From:** Anna (from the chat)\n\n**Background**\n\n**Outcome**",
                "### Garden party\n\n**From:** Anna (from the chat)\n\n**Background**\n\n**Outcome**\n\n⏳ Deferred: until spring",
                1,
            );
    });
    e.tick(at(2026, 11, 16, 9, 0)).await;
    e.tick(at(2026, 11, 16, 9, 1)).await;
    assert!(closed(e, NOV15));
    assert_eq!(decisions_of(e), ["We buy a second yellow bin."]);
    assert_eq!(tasks_of(e), ["Ben orders the bin"]);
    // the box at the top; the room hears nothing
    let closed_page = page(e);
    let boxed = &closed_page[page::box_range(&closed_page).unwrap()];
    // the decision under its topic, and nothing that is none: not the task, the open
    // question, what was put off or what nobody got to
    assert_eq!(
        boxed,
        ":::success\n**Result of the plenum**\n\n**Bins**\n\n- ✅ We buy a second yellow bin.\n:::"
    );
    assert!(said_nothing(e), "{:?}", e.chat.texts());
    // what was put off and what was not reached wait for the next page, in the same shape
    let st = e.state.lock().await;
    let waiting = &st.plenums["house"].open_topics;
    let headings: Vec<&str> = waiting.iter().map(|t| t.heading.as_str()).collect();
    assert_eq!(headings, ["### Garden party", "### Tool shelf"]);
    for t in waiting {
        assert!(t.block.contains("Carried over from the"), "{}", t.block);
        assert_eq!(t.block.matches("**Background**").count(), 1, "{}", t.block);
        assert!(t.block.ends_with("\n\n**Outcome**"), "{}", t.block);
        assert!(!t.block.contains("Deferred: until spring"), "{}", t.block);
    }
}

#[tokio::test]
async fn a_page_with_the_label_of_before_still_closes_with_its_results() {
    // a page made by the version before: "**Result:**" below each topic
    let t = setup(vec![plenum("house", "House plenum", ROOM)]);
    let e = &t.engine;
    pages_made(e).await;
    edit_page(e, PAGE, |t| {
        *t = t.replacen(
            page::TOPIC_MARKER,
            &format!(
                "### Bins\n\n**From:** Anna (from the chat)\n\n**Result:** yellow ones\n\nDecision: We buy yellow bins.\n\n- [ ] Ben: order them\n\n### Garden\n\n**From:** Anna (from the chat)\n\n**Result:**\n\n{}",
                page::TOPIC_MARKER
            ),
            1,
        );
    });
    e.tick(at(2026, 11, 16, 9, 0)).await;
    e.tick(at(2026, 11, 16, 9, 1)).await;
    assert!(closed(e, NOV15));
    assert_eq!(decisions_of(e), ["We buy yellow bins."]);
    assert_eq!(tasks_of(e), ["Ben: order them"]);
    // the topic without a result waits for the next page, with the labels pages have now
    let st = e.state.lock().await;
    let waiting = &st.plenums["house"].open_topics;
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert_eq!(waiting[0].heading, "### Garden");
    assert!(
        waiting[0]
            .block
            .contains(".*\n\n**From:** Anna (from the chat)\n\n**Background**\n\n**Outcome**")
            && waiting[0].block.ends_with("\n\n**Outcome**"),
        "{}",
        waiting[0].block
    );
}

#[tokio::test]
async fn a_page_written_in_german_closes_with_its_results() {
    let t = setup(vec![plenum("house", "House plenum", ROOM)]);
    let e = &t.engine;
    pages_made(e).await;
    edit_page(e, PAGE, |t| {
        *t = t.replacen(
            page::TOPIC_MARKER,
            &format!(
                "### Tonnen\n\n**Hintergrund**\n\nDie gelbe ist donnerstags voll.\n\n**Entscheidungen bisher**\n\n**Beschlüsse**\n\n* 2024: eine gelbe Tonne reicht\n\n**Ergebnis**\n\n✅ Beschlossen: Wir kaufen eine zweite gelbe Tonne.\n\n➡️ Aufgabe: Ben bestellt die Tonne\n\n### Fest\n\n**Hintergrund**\n\nWer organisiert es?\n\n**Ergebnis**\n\nVertagt auf das Frühjahr.\n\n### Keller\n\n**Hintergrund**\n\n**Ergebnis**\n\n**Beschlüsse**\n\n* Wir räumen ihn aus.\n\n**Aufgaben**\n\n* Cara bestellt den Container\n\n### Flur\n\n**Hintergrund**\n\n**Ergebnis**\n\nBeschluss: vertagt\n\n### Hof\n\n**Hintergrund**\n\n**Ergebnis**\n\nNächstes Mal: bitte Tassen mitbringen\n\n{}",
                page::TOPIC_MARKER
            ),
            1,
        );
    });
    e.tick(at(2026, 11, 16, 9, 0)).await;
    e.tick(at(2026, 11, 16, 9, 1)).await;
    assert!(closed(e, NOV15));
    // what was decided at this plenum, not what the background tells of 2024
    assert_eq!(
        decisions_of(e),
        ["Wir kaufen eine zweite gelbe Tonne.", "Wir räumen ihn aus."]
    );
    assert_eq!(
        tasks_of(e),
        ["Ben bestellt die Tonne", "Cara bestellt den Container"]
    );
    // put off: on the next page; "Nächstes Mal: …" is a remark, the topic was talked about
    let st = e.state.lock().await;
    let headings: Vec<&str> = (st.plenums["house"].open_topics.iter())
        .map(|t| t.heading.as_str())
        .collect();
    assert_eq!(headings, ["### Fest", "### Flur"]);
    for t in &st.plenums["house"].open_topics {
        assert_eq!(t.block.matches("**Hintergrund**").count(), 1, "{}", t.block);
        assert!(!t.block.contains("**Background**"), "{}", t.block);
        assert!(t.block.ends_with("\n\n**Outcome**"), "{}", t.block);
    }
}
