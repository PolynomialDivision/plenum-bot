//! The result of a plenum on its page (`result_box.rs`, docs/PLENUM-PAGES.md §16): the
//! decisions its minutes record, in a box at the top, in the wiki only; kept in step with the
//! minutes while it is the bot's, and left alone once people changed it.

use super::*;
use crate::state::{BoxLeft, OwnBox};

const PAGE: &str = "House plenum 2026-11-01";
const NOVEMBER: &str = "house-series#2026-11-01";

fn page(e: &Engine<FakeWiki, FakeChat>) -> String {
    e.wiki.by_title(PAGE).expect("the page").text
}

fn boxes(e: &Engine<FakeWiki, FakeChat>) -> Vec<String> {
    let text = page(e);
    (page::boxes(&text).into_iter())
        .map(|r| text[r].to_owned())
        .collect()
}

fn own_box(e: &Engine<FakeWiki, FakeChat>) -> Option<OwnBox> {
    let st = e.state.try_lock().unwrap();
    st.plenums["house"].meetings[NOVEMBER]
        .close
        .decisions_box
        .clone()
}

fn writes(e: &Engine<FakeWiki, FakeChat>) -> u32 {
    *e.wiki.writes.lock().unwrap()
}

/// The box with these lines below its title.
fn boxed(lines: &str) -> String {
    format!(":::success\n**Result of the plenum**\n\n{lines}\n:::")
}

/// A tick every minute of 2 November from `from` to `to` (hour, minute); none may fail.
async fn minutes_pass(e: &Engine<FakeWiki, FakeChat>, from: (u32, u32), to: (u32, u32)) {
    for m in from.0 * 60 + from.1..=to.0 * 60 + to.1 {
        let report = e.tick(at(2026, 11, 2, m / 60, m % 60)).await;
        assert!(report.failed.is_empty(), "{:?}", report.failed);
    }
}

/// The page of 1 November with the topic "Bins" from the chat, and `outcome` written below
/// its "Outcome" at the plenum.
async fn page_with(e: &Engine<FakeWiki, FakeChat>, outcome: &str) {
    e.command(&room(), &anna(), cmd("!top Bins"), at(2026, 10, 20, 12, 0))
        .await;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    edit_doc(e, PAGE, |t| {
        *t = t.replacen("\n**Outcome**", &format!("\n**Outcome**\n\n{outcome}"), 1);
    });
}

/// [`page_with`], closed the morning after (the box written at 9:00, seen at 9:01).
async fn closed_with(e: &Engine<FakeWiki, FakeChat>, outcome: &str) {
    page_with(e, outcome).await;
    minutes_pass(e, (9, 0), (9, 1)).await;
    let st = e.state.lock().await;
    assert!(st.plenums["house"].meetings[NOVEMBER].close.done);
}

fn change(e: &Engine<FakeWiki, FakeChat>, from: &str, to: &str) {
    edit_doc(e, PAGE, |t| {
        assert!(t.contains(from), "{from} in {t}");
        *t = t.replacen(from, to, 1);
    });
}

const YELLOW: &str = "- ✅ We buy yellow bins.";

#[tokio::test]
async fn the_result_is_what_was_decided_with_what_belongs_to_it_and_nothing_else() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    page_with(
        e,
        "We talked for an hour. Anna said it was decided long ago, Ben disagreed.\n\n\
         ✅ Approved: We buy a dryer for about 1,000 €.\n\n\
         - It goes into the third bathroom.\n\
         \x20\x20- Only from October to March.\n\n\
         ❌ Rejected: a second freezer\n\n\
         ⏳ Postponed: the bike shed\n\n\
         ➡️ ToDo: Ben orders the dryer\n\n\
         ❓ Who pays for the electricity?\n\n\
         Decision: maybe a new lamp, to be discussed\n\n\
         - [ ] Cara: ask the landlord",
    )
    .await;
    let before = page(e);
    minutes_pass(e, (9, 0), (9, 1)).await;
    let want = boxed(
        "**Bins**\n\n\
         - ✅ We buy a dryer for about 1,000 €.\n\
         \x20\x20- It goes into the third bathroom.\n\
         \x20\x20\x20\x20- Only from October to March.\n\
         - ❌ Rejected: a second freezer",
    );
    assert_eq!(boxes(e), [want.as_str()]);
    // in place of its marker; every word of the minutes is where it was
    assert_eq!(
        page(e),
        before.replace(page::RESULT_MARKER, &format!("\n\n{want}\n\n"))
    );
    // only in the wiki: the room got nothing of the close, nobody was written to
    assert!(e.chat.texts().is_empty(), "{:?}", e.chat.texts());
    assert!(admin_notes(e).is_empty() && e.chat.dms.lock().unwrap().is_empty());
    // the bot's own box is never read as minutes: the lists have each decision once, and
    // the days after it nothing is written
    let list = e.wiki.by_title("House plenum: Decisions").unwrap().text;
    assert_eq!(list.matches("We buy a dryer").count(), 1, "{list}");
    let n = writes(e);
    minutes_pass(e, (9, 2), (13, 0)).await;
    assert_eq!(writes(e), n, "nothing changed: nothing written");
    assert_eq!(page(e).matches(page::BOX_TITLE).count(), 1);
}

#[tokio::test]
async fn a_plenum_without_the_setting_gets_no_box_and_its_pages_no_place_for_one() {
    let mut kitchen = plenum("house", "House plenum", "!house:x");
    kitchen.decision_summary = false;
    let t = setup(vec![kitchen]);
    let e = &t.engine;
    page_with(e, "Decision: We buy yellow bins.").await;
    let before = page(e);
    assert!(!before.contains(page::RESULT_MARKER), "{before}");
    minutes_pass(e, (9, 0), (9, 1)).await;
    {
        let st = e.state.lock().await;
        let close = &st.plenums["house"].meetings[NOVEMBER].close;
        assert!(close.done && close.decisions_box.is_none());
    }
    // the decision is in the plenum's list as always; the page is as people wrote it
    let list = e.wiki.by_title("House plenum: Decisions").unwrap().text;
    assert!(list.contains("* We buy yellow bins."), "{list}");
    assert_eq!(page(e), before);
    change(e, "yellow bins", "green bins");
    minutes_pass(e, (9, 2), (12, 0)).await;
    assert!(boxes(e).is_empty());
    assert!(e.chat.texts().is_empty());
}

#[tokio::test]
async fn minutes_without_a_decision_get_no_box_until_they_have_one() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    closed_with(
        e,
        "We decided to talk about it again.\n\n⏳ Postponed: the bins\n\n❓ Who decides?\n\n➡️ ToDo: Ben asks",
    )
    .await;
    assert!(boxes(e).is_empty(), "{}", page(e));
    assert!(page(e).contains(page::RESULT_MARKER), "its place is kept");
    assert_eq!(own_box(e), Some(OwnBox::default()));
    let n = writes(e);
    minutes_pass(e, (9, 2), (11, 0)).await;
    assert_eq!(writes(e), n);
    // a decision is written into the minutes a day later: the box comes, once it settled
    change(e, "⏳ Postponed: the bins", "Decision: We buy yellow bins.");
    minutes_pass(e, (11, 1), (11, 50)).await;
    assert!(boxes(e).is_empty(), "still being written");
    minutes_pass(e, (11, 51), (12, 30)).await;
    assert_eq!(boxes(e), [boxed(&format!("**Bins**\n\n{YELLOW}"))]);
    assert!(!page(e).contains(page::RESULT_MARKER));
    assert!(e.chat.texts().is_empty());
}

#[tokio::test]
async fn the_box_follows_the_minutes_and_goes_with_their_last_decision() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    closed_with(e, "Decision: We buy yellow bins.").await;
    assert_eq!(boxes(e), [boxed(&format!("**Bins**\n\n{YELLOW}"))]);
    // corrected, and a line added that belongs to it (the lists keep no such line: the
    // box changes by itself)
    change(
        e,
        "Decision: We buy yellow bins.",
        "Decision: We buy green bins.\n\n- two of them, for the yard",
    );
    minutes_pass(e, (9, 2), (10, 0)).await;
    assert_eq!(boxes(e), [boxed(&format!("**Bins**\n\n{YELLOW}"))]);
    minutes_pass(e, (10, 1), (10, 30)).await;
    let green = boxed("**Bins**\n\n- ✅ We buy green bins.\n\x20\x20- two of them, for the yard");
    assert_eq!(boxes(e), [green.as_str()]);
    // repeated looks write nothing more
    let n = writes(e);
    minutes_pass(e, (10, 31), (13, 0)).await;
    assert_eq!((writes(e), boxes(e)), (n, vec![green]));
    // the decision is taken out again: no box, its place kept; and that is stable too
    edit_doc(e, PAGE, |t| {
        *t = t.replacen(
            "Decision: We buy green bins.\n\n- two of them, for the yard",
            "We could not agree.",
            1,
        );
    });
    minutes_pass(e, (13, 1), (14, 30)).await;
    assert!(boxes(e).is_empty(), "{}", page(e));
    assert_eq!(page(e).matches(page::RESULT_MARKER).count(), 1);
    assert_eq!(own_box(e), Some(OwnBox::default()));
    let n = writes(e);
    minutes_pass(e, (14, 31), (17, 0)).await;
    assert_eq!(writes(e), n);
    assert!(e.chat.texts().is_empty() && admin_notes(e).is_empty());
}

#[tokio::test]
async fn a_box_taken_off_the_page_is_not_put_back() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    closed_with(e, "Decision: We buy yellow bins.").await;
    let was = boxes(e).remove(0);
    change(e, &was, "");
    change(
        e,
        "Decision: We buy yellow bins.",
        "Decision: We buy green bins.",
    );
    minutes_pass(e, (9, 2), (12, 0)).await;
    assert!(boxes(e).is_empty(), "{}", page(e));
    assert_eq!(own_box(e).unwrap().left, Some(BoxLeft::Removed));
    let notes = admin_notes(e);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].contains("someone took it off the page")
            && notes[0].contains("https://wiki.test/doc/house-plenum-2026-11-01"),
        "{notes:?}"
    );
    assert!(e.chat.texts().is_empty());
}

#[tokio::test]
async fn a_change_made_while_the_bot_writes_is_kept() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    closed_with(e, "Decision: We buy yellow bins.\n\nBen was against it.").await;
    change(
        e,
        "Decision: We buy yellow bins.",
        "Decision: We buy green bins.",
    );
    minutes_pass(e, (9, 2), (10, 0)).await;
    // just when the bot replaces its box, Cara saves a word in it; and Ben a line of the
    // minutes further down, in the same moment
    *e.wiki.race.lock().unwrap() = Some((
        YELLOW.to_owned(),
        "- ✅ We buy yellow bins (Cara: two).".to_owned(),
    ));
    edit_doc(e, PAGE, |t| {
        *t = t.replacen("Ben was against it.", "Ben was against it at first.", 1)
    });
    minutes_pass(e, (10, 1), (11, 10)).await;
    let text = page(e);
    assert!(
        text.contains("- ✅ We buy yellow bins (Cara: two)."),
        "{text}"
    );
    assert!(text.contains("Ben was against it at first."), "{text}");
    assert_eq!(text.matches(page::BOX_TITLE).count(), 1, "{text}");
    assert_eq!(own_box(e).unwrap().left, Some(BoxLeft::Changed));
    assert_eq!(admin_notes(e).len(), 1);
    // the lists follow the page all the same
    let st = e.state.lock().await;
    let decisions: Vec<&str> = (st.plenums["house"].decisions.iter())
        .map(|d| d.text.as_str())
        .collect();
    assert_eq!(decisions, ["We buy green bins."]);
}

/// A write whose answer is lost (it went through), a write that never arrives, and a restart
/// between a write and the next look: always one box, and never one the bot does not know.
#[tokio::test]
async fn a_lost_answer_a_failed_write_and_a_restart_leave_one_box_the_bot_knows() {
    let want = boxed(&format!("**Bins**\n\n{YELLOW}"));
    // the answer to the box's write is lost: the write is on the page
    let mut t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    page_with(&t.engine, "Decision: We buy yellow bins.").await;
    *t.engine.wiki.lose_answer.lock().unwrap() = true;
    let report = t.engine.tick(at(2026, 11, 2, 9, 0)).await;
    assert!(!report.unavailable.is_empty(), "{report:?}");
    assert_eq!(boxes(&t.engine), [want.as_str()]);
    // and the bot is restarted before it looks again
    restart(&mut t).await;
    let e = &t.engine;
    minutes_pass(e, (9, 1), (9, 5)).await;
    assert_eq!(boxes(e), [want.as_str()]);
    let own = own_box(e).unwrap();
    assert_eq!(
        (own.written, own.writing, own.left),
        (Some(crate::merge::stamp(&want)), None, None)
    );
    assert!(
        e.state.lock().await.plenums["house"].meetings[NOVEMBER]
            .close
            .done
    );
    // it is the bot's: a correction still reaches it
    change(
        e,
        "Decision: We buy yellow bins.",
        "Decision: We buy green bins.",
    );
    minutes_pass(e, (9, 6), (10, 30)).await;
    assert_eq!(boxes(e), [want.replace("yellow", "green")]);

    // the wiki is down when the box should be written: the close does not wait for it,
    // and the box comes once the minutes have said the same for an hour
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    page_with(e, "Decision: We buy yellow bins.").await;
    *e.wiki.fail.lock().unwrap() = true;
    e.tick(at(2026, 11, 2, 9, 0)).await;
    *e.wiki.fail.lock().unwrap() = false;
    minutes_pass(e, (9, 1), (9, 3)).await;
    assert!(
        e.state.lock().await.plenums["house"].meetings[NOVEMBER]
            .close
            .done
    );
    minutes_pass(e, (9, 4), (10, 30)).await;
    assert_eq!(boxes(e), [want.as_str()]);
    assert_eq!(
        own_box(e).unwrap().written,
        Some(crate::merge::stamp(&want))
    );
    assert!(admin_notes(e).is_empty());
}

/// A write that is answered but never shows on the page (a browser's save won, every time):
/// tried three times, then given up and said, and the page is not written to again.
#[tokio::test]
async fn a_box_that_never_stays_is_given_up() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    page_with(e, "Decision: We buy yellow bins.").await;
    let unboxed = page(e);
    for m in 0..=400 {
        e.tick(at(2026, 11, 2, 9 + m / 60, m % 60)).await;
        // as the browser's copy overwrites it
        edit_doc(e, PAGE, |t| *t = unboxed.clone());
    }
    assert!(
        e.state.lock().await.plenums["house"].meetings[NOVEMBER]
            .close
            .done
    );
    let own = own_box(e).unwrap();
    assert_eq!(own.left, Some(BoxLeft::Lost));
    let notes = admin_notes(e);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].contains("was not on the page afterwards"),
        "{notes:?}"
    );
    let n = writes(e);
    minutes_pass(e, (16, 0), (18, 0)).await;
    assert_eq!(writes(e), n);
}

/// Outline gives the page back in its own spelling (other list marks, more empty lines):
/// the box is still the bot's, and a change replaces exactly what the page has.
#[tokio::test]
async fn the_box_in_outlines_own_spelling_is_still_the_bots() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    *e.wiki.respell.lock().unwrap() = true;
    closed_with(e, "Decision: We buy yellow bins.\n\n- two of them").await;
    let shown = boxes(e).remove(0);
    assert!(
        shown.contains("\n* ✅ We buy yellow bins.\n\n  * two of them"),
        "{shown}"
    );
    assert_eq!(
        own_box(e).unwrap().written,
        Some(crate::merge::stamp(&shown))
    );
    let n = writes(e);
    minutes_pass(e, (9, 2), (11, 0)).await;
    assert_eq!(writes(e), n, "its own spelling is no change");
    change(
        e,
        "Decision: We buy yellow bins.",
        "Decision: We buy green bins.",
    );
    minutes_pass(e, (11, 1), (12, 30)).await;
    let now = boxes(e);
    assert_eq!(now.len(), 1, "{now:?}");
    assert!(now[0].contains("* ✅ We buy green bins.") && !now[0].contains("yellow"));
    assert_eq!(own_box(e).unwrap().left, None);
    assert!(admin_notes(e).is_empty());
}

/// The box a version before wrote (decisions, topics and tasks in one), on a page that
/// version closed more than an hour ago (a close is followed by one look at its box, an hour
/// later: a page closed just before the update gets the new box then).
async fn before_the_update(e: &Engine<FakeWiki, FakeChat>, old: &str) {
    minutes_pass(e, (9, 2), (10, 30)).await;
    let now = boxes(e).remove(0);
    change(e, &now, old);
    let mut st = e.state.try_lock().unwrap();
    let close = &mut (st.plenums.get_mut("house").unwrap().meetings)
        .get_mut(NOVEMBER)
        .unwrap()
        .close;
    close.decisions_box = None;
    close.box_written = Some(crate::merge::stamp(old));
}

const OLD: &str = ":::success\n**Result of the plenum** (filled in by the bot when the minutes were closed)\n\n- ✅ Bins: We buy yellow bins.\n- 📌 Tasks: Ben: order them\n:::";

#[tokio::test]
async fn the_box_of_the_version_before_stays_until_the_pages_minutes_change() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    closed_with(e, "Decision: We buy yellow bins.\n\n- [ ] Ben: order them").await;
    before_the_update(e, OLD).await;
    // the update alone rewrites no page
    let n = writes(e);
    minutes_pass(e, (10, 31), (13, 0)).await;
    assert_eq!((writes(e), boxes(e)), (n, vec![OLD.to_owned()]));
    // its minutes are corrected: the decisions' box takes the old one's place
    change(
        e,
        "Decision: We buy yellow bins.",
        "Decision: We buy green bins.",
    );
    minutes_pass(e, (13, 1), (14, 30)).await;
    assert_eq!(boxes(e), [boxed("**Bins**\n\n- ✅ We buy green bins.")]);
    assert!(admin_notes(e).is_empty() && e.chat.texts().is_empty());

    // one people changed since is theirs: left as it is, and nobody is told (the bot of
    // before left it alone as silently)
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    closed_with(e, "Decision: We buy yellow bins.").await;
    before_the_update(e, OLD).await;
    let edited = OLD.replace("Ben: order them", "Ben: order them (done)");
    change(e, OLD, &edited);
    change(
        e,
        "Decision: We buy yellow bins.",
        "Decision: We buy green bins.",
    );
    minutes_pass(e, (10, 31), (13, 0)).await;
    assert_eq!(boxes(e), [edited]);
    assert!(admin_notes(e).is_empty());

    // and with the setting off no box of before is touched at all
    let mut off = plenum("house", "House plenum", "!house:x");
    off.decision_summary = false;
    let t = setup(vec![off]);
    let e = &t.engine;
    page_with(e, "Decision: We buy yellow bins.").await;
    minutes_pass(e, (9, 0), (9, 1)).await;
    edit_doc(e, PAGE, |t| {
        *t = t.replacen("## Topics", &format!("{OLD}\n\n## Topics"), 1)
    });
    {
        let mut st = e.state.lock().await;
        (st.plenums.get_mut("house").unwrap().meetings)
            .get_mut(NOVEMBER)
            .unwrap()
            .close
            .box_written = Some(crate::merge::stamp(OLD));
    }
    change(
        e,
        "Decision: We buy yellow bins.",
        "Decision: We buy green bins.",
    );
    minutes_pass(e, (9, 2), (12, 0)).await;
    assert_eq!(boxes(e), [OLD.to_owned()]);
}

/// A page without the result's marker (a template of the house's own): the box goes above
/// the topics, and is found and kept in step there as anywhere.
#[tokio::test]
async fn a_page_without_the_marker_gets_its_box_above_the_topics() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    page_with(e, "Decision: We buy yellow bins.").await;
    edit_doc(e, PAGE, |t| {
        *t = t.replacen(&format!("{}\n\n", page::RESULT_MARKER), "", 1)
    });
    minutes_pass(e, (9, 0), (9, 1)).await;
    let want = boxed(&format!("**Bins**\n\n{YELLOW}"));
    assert!(
        page(e).contains(&format!("{want}\n\n## Topics")),
        "{}",
        page(e)
    );
    assert_eq!(boxes(e), [want]);
}

/// Pages older than the weeks they are watched closely are read once a day, a few a tick:
/// after months without the bot nothing comes due at once, and a change on an old page still
/// reaches the lists and its box.
#[tokio::test]
async fn old_pages_are_read_once_a_day_and_a_few_at_a_time() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    // the meetings of November to March, each with a decision, closed the day after
    let months = [
        (2026, 11, 1),
        (2026, 12, 6),
        (2027, 1, 3),
        (2027, 2, 7),
        (2027, 3, 7),
    ];
    let mut ids = Vec::new();
    for (y, m, d) in months {
        let title = format!("House plenum {y}-{m:02}-{d:02}");
        e.tick(at(y, m, d, 12, 0)).await;
        edit_doc(e, &title, |t| {
            t.push_str(&format!("\nDecision: Month {m} is decided.\n"))
        });
        // (closed at 9:00, and looked at once more an hour later, as after every close)
        for min in 0..100 {
            e.tick(at(y, m, d + 1, 9 + min / 60, min % 60)).await;
        }
        ids.push(e.wiki.by_title(&title).expect("the page").id);
    }
    // the bot is away until June; then it runs for a day
    let reads_of = |e: &Engine<FakeWiki, FakeChat>| -> Vec<String> {
        (e.wiki.reads.lock().unwrap().iter())
            .filter(|id| ids.contains(id))
            .cloned()
            .collect()
    };
    let before = reads_of(e).len();
    let mut most = 0;
    for min in 0..(24 * 60) {
        let had = reads_of(e).len();
        e.tick(at(2027, 6, 1, min / 60, min % 60)).await;
        most = most.max(reads_of(e).len() - had);
    }
    let day: Vec<String> = reads_of(e).split_off(before);
    assert_eq!(most, 2, "at most two old pages a tick");
    for id in &ids {
        assert_eq!(
            day.iter().filter(|r| *r == id).count(),
            1,
            "{id}: once a day"
        );
    }
    // someone corrects the minutes of December: seen the next day, followed once settled
    edit_doc(e, "House plenum 2026-12-06", |t| {
        *t = t.replacen(
            "Decision: Month 12 is decided.",
            "Decision: Month 12 is undone.",
            1,
        )
    });
    for min in 0..(24 * 60) {
        e.tick(at(2027, 6, 2, min / 60, min % 60)).await;
    }
    let text = e.wiki.by_title("House plenum 2026-12-06").unwrap().text;
    assert!(text.contains("- ✅ Month 12 is undone."), "{text}");
    assert_eq!(text.matches(page::BOX_TITLE).count(), 1, "{text}");
    let list = e.wiki.by_title("House plenum: Decisions").unwrap().text;
    assert!(list.contains("* Month 12 is undone."), "{list}");
    // the other pages were not written to
    for (y, m, d) in [(2026, 11, 1), (2027, 1, 3)] {
        let text = e
            .wiki
            .by_title(&format!("House plenum {y}-{m:02}-{d:02}"))
            .unwrap()
            .text;
        assert!(
            text.contains(&format!("- ✅ Month {m} is decided.")),
            "{text}"
        );
    }
    assert!(admin_notes(e).is_empty());
}

/// The setting switched off while a change of the box waits: nothing of it is written, and
/// the page is not watched closely for it for ever.
#[tokio::test]
async fn a_box_that_waits_when_the_setting_goes_is_dropped() {
    let mut t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    closed_with(&t.engine, "Decision: We buy yellow bins.").await;
    minutes_pass(&t.engine, (9, 2), (10, 30)).await;
    // (a line of its own under the decision: the lists keep none, only the box would change)
    change(
        &t.engine,
        "Decision: We buy yellow bins.",
        "Decision: We buy yellow bins.\n\n- two of them",
    );
    minutes_pass(&t.engine, (10, 31), (10, 50)).await;
    assert!(own_box(&t.engine).unwrap().wanted.is_some());
    t.engine.plenums[0].decision_summary = false;
    let e = &t.engine;
    let before = boxes(e);
    minutes_pass(e, (10, 51), (13, 0)).await;
    assert_eq!(boxes(e), before);
    let id = e.wiki.by_title(PAGE).unwrap().id;
    let reads = |e: &Engine<FakeWiki, FakeChat>| {
        (e.wiki.reads.lock().unwrap().iter())
            .filter(|r| **r == id)
            .count()
    };
    for min in 0..(24 * 60) {
        e.tick(at(2026, 12, 20, min / 60, min % 60)).await;
    }
    let n = reads(e);
    for min in 0..(24 * 60) {
        e.tick(at(2026, 12, 21, min / 60, min % 60)).await;
    }
    assert_eq!(reads(e), n + 1, "an old page: read once a day");
}
