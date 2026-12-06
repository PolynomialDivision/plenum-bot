use super::super::fakes::*;
use super::*;
use crate::state::Carried;
use chrono::TimeZone;

mod follow;
mod review;

pub fn plenum(key: &str, name: &str, room: &str) -> Plenum {
    Plenum {
        key: key.into(),
        name: name.into(),
        room: room.try_into().unwrap(),
        collection: "Plena".into(),
        calendar: format!("plenum-{key}"),
        prepare_days: 3,
        remind_minutes: 30,
        duration_minutes: 120,
        close_after_hours: 12,
        organizers: HashSet::new(),
        group: None,
        require_group: None,
        manage_room: true,
        access: Access::House,
        publication: Publication::Full,
        messages: Messages::All,
        room_settings: true,
        page_after_days: None,
    }
}

pub struct T {
    pub engine: Engine<FakeWiki, FakeChat>,
    pub dir: tempfile::TempDir,
}

/// An engine with chat minutes switched on and the plenums' calendars: the 1st and the 15th
/// of November and December 2026, 19:00 to 21:00.
pub fn setup(plenums: Vec<Plenum>) -> T {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = Engine::new(
        plenums,
        "Europe/Berlin".parse().unwrap(),
        FakeWiki::default(),
        FakeChat::default(),
        HashSet::from(["@admin:example.org".try_into().unwrap()]),
        State::default(),
        dir.path().join("state.json"),
    );
    engine.minutes.from_chat = true;
    {
        let mut st = engine.state.try_lock().unwrap();
        for p in &engine.plenums {
            let ps = st.plenums.entry(p.key.clone()).or_default();
            ps.occurrences = ["2026-11-01", "2026-11-15", "2026-12-01", "2026-12-15"]
                .iter()
                .map(|d| occ(&format!("{}#{d}", p.key), &format!("{d} 19:00")))
                .collect();
            ps.calendar_read = Some(at(2026, 10, 1, 0, 0));
        }
    }
    T { engine, dir }
}

pub fn occ(id: &str, start: &str) -> Occurrence {
    let start: MeetingKey = start.parse().unwrap();
    Occurrence {
        id: id.into(),
        start,
        end: Some(start.0 + Duration::hours(2)),
    }
}

/// Berlin local time.
pub fn at(y: i32, m: u32, d: u32, h: u32, min: u32) -> DateTime<Utc> {
    let tz: Tz = "Europe/Berlin".parse().unwrap();
    tz.with_ymd_and_hms(y, m, d, h, min, 0)
        .unwrap()
        .with_timezone(&Utc)
}

pub fn room() -> OwnedRoomId {
    "!house:example.org".try_into().unwrap()
}

pub fn msg(event: &str, who: &str, body: &str, sent: DateTime<Utc>) -> ChatMessage {
    ChatMessage {
        event: event.into(),
        thread: event.into(),
        sender: format!("@{}:example.org", who.to_lowercase())
            .try_into()
            .unwrap(),
        sender_name: who.into(),
        body: body.into(),
        sent_at: sent,
    }
}

pub fn person(who: &str) -> Sender {
    Sender {
        id: format!("@{}:example.org", who.to_lowercase())
            .try_into()
            .unwrap(),
        name: who.into(),
    }
}

pub const SAMPLE: &str = "\
Protokoll Hausplenum 15.11.
Anwesend: Anna, Ben, Cara

Fahrradkeller: zu voll, jedes Rad bekommt ein Namensschild.
Beschluss: Räder ohne Schild kommen im Januar in die Werkstatt.
Aufgabe: Anna besorgt Schilder bis 30.11.
Vertagt: Werkzeugregal";

/// The pages up to the meeting of 15 November are made (the November meetings are
/// prepared three days before).
pub async fn pages_made(e: &Engine<FakeWiki, FakeChat>) {
    e.tick(at(2026, 11, 12, 19, 0)).await;
}

/// The chat minutes' sections, each as a document: the page's ID, title, URL and parent, the
/// section's text.
pub fn copies(e: &Engine<FakeWiki, FakeChat>) -> Vec<Doc> {
    (e.wiki.docs.lock().unwrap().iter())
        .filter(|(_, del)| !del)
        .filter_map(|(d, _)| {
            let r = page::chat_section(&d.text)?;
            Some(Doc {
                text: d.text[r.range].to_owned(),
                ..d.clone()
            })
        })
        .collect()
}

pub fn doc_by_id(e: &Engine<FakeWiki, FakeChat>, id: &str) -> Option<Doc> {
    (e.wiki.docs.lock().unwrap().iter())
        .find(|(d, del)| d.id == id && !del)
        .map(|(d, _)| d.clone())
}

pub fn replies(e: &Engine<FakeWiki, FakeChat>) -> Vec<String> {
    (e.chat.replies.lock().unwrap().iter())
        .map(|r| r.3.clone())
        .collect()
}

pub fn reactions(e: &Engine<FakeWiki, FakeChat>) -> usize {
    e.chat.reactions.lock().unwrap().len()
}

/// A restart: a new engine from the files, the same wiki and chat.
pub async fn restart(t: &mut T) {
    let path = t.dir.path().join("state.json");
    let state = State::load(&path).await.unwrap();
    let old = &mut t.engine;
    let wiki = std::mem::take(&mut old.wiki);
    let chat = std::mem::take(&mut old.chat);
    let minutes = old.minutes.clone();
    let mut engine = Engine::new(
        old.plenums.clone(),
        old.tz,
        wiki,
        chat,
        old.admins.clone(),
        state,
        path,
    );
    engine.minutes = minutes;
    t.engine = engine;
}

async fn take_reply(
    e: &Engine<FakeWiki, FakeChat>,
    who: &Sender,
    cmd: &str,
    replied: ChatMessage,
    now: DateTime<Utc>,
) -> String {
    let keys: Vec<&str> = e.plenums.iter().map(|p| p.key.as_str()).collect();
    let cmd = crate::commands::parse_for(cmd, &keys).unwrap();
    let origin = Origin {
        this: None,
        replied: Some(replied),
    };
    e.answer(&room(), who, cmd, origin, now, Scope::Room)
        .await
        .join("\n\n")
}

#[tokio::test]
async fn a_minutes_message_makes_one_section_one_reaction_and_one_reply() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 12);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    let c = copies(e);
    assert_eq!(c.len(), 1, "{c:?}");
    // a section of the meeting's page: no second document
    assert_eq!(c[0].title, "House plenum 2026-11-15");
    assert_eq!(
        e.wiki
            .docs
            .lock()
            .unwrap()
            .iter()
            .filter(|(d, _)| d.title.contains("Chat minutes"))
            .count(),
        0
    );
    assert!(
        c[0].text.contains(
            "📥 Posted in Matrix on 16 November 2026 at 10:12 · [View in Matrix](https://matrix.to/#/!house:example.org/$m1?via=example.org)"
        ),
        "{}",
        c[0].text
    );
    let notice = c[0].text.lines().nth(1).unwrap();
    assert!(!notice.contains("Anna"), "nobody's name: {notice}");
    assert!(c[0].text.contains("Beschluss: Räder ohne Schild"));
    assert_eq!(reactions(e), 1);
    let r = replies(e);
    assert_eq!(r.len(), 1);
    assert!(r[0].starts_with("📥 Filed as the minutes of House plenum, Sunday, 15 November 2026 at 19:00: https://wiki.test/doc/"), "{}", r[0]);
    assert!(r[0].contains("Decisions (1)") && r[0].contains("Postponed (1): Werkzeugregal"));
    let (_, thread, event, _, _) = e.chat.replies.lock().unwrap()[0].clone();
    assert_eq!((thread.as_str(), event.as_str()), ("$m1", "$m1"));
    // nothing new in the timeline
    assert_eq!(e.chat.texts().len(), 1, "the link message only");

    // delivered again: nothing more
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    e.tick(at(2026, 11, 16, 10, 13)).await;
    assert_eq!((copies(e).len(), reactions(e), replies(e).len()), (1, 1, 1));
    let st = e.state.lock().await;
    let f = &st.minutes.plenums["house"].filings["house#2026-11-15"];
    assert_eq!(f.read.decisions.len(), 1);
    assert!(!f.pending);
}

#[tokio::test]
async fn a_restart_between_saving_and_writing_makes_one_section() {
    let mut t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    pages_made(&t.engine).await;
    let now = at(2026, 11, 16, 10, 0);
    // the wiki fails right after the message is saved
    *t.engine.wiki.fail.lock().unwrap() = true;
    t.engine
        .message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    assert!(copies(&t.engine).is_empty());
    assert_eq!(
        reactions(&t.engine),
        1,
        "📥 at once, the reply after the copy"
    );
    assert!(replies(&t.engine).is_empty());
    restart(&mut t).await;
    let e = &t.engine;
    e.tick(at(2026, 11, 16, 10, 1)).await; // still down
    *e.wiki.fail.lock().unwrap() = false;
    e.tick(at(2026, 11, 16, 10, 2)).await;
    e.tick(at(2026, 11, 16, 10, 3)).await;
    assert_eq!((copies(e).len(), reactions(e), replies(e).len()), (1, 1, 1));
}

#[tokio::test]
async fn a_crash_between_the_write_and_saving_it_writes_nothing_twice() {
    // the first write lands on the page, its answer never comes, the bot restarts
    let mut t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    pages_made(&t.engine).await;
    let now = at(2026, 11, 16, 10, 0);
    *t.engine.wiki.lose_answer.lock().unwrap() = true;
    t.engine
        .message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    assert_eq!(copies(&t.engine).len(), 1, "it landed");
    assert!(
        !filing_of(&t.engine, NOV15).created,
        "and the bot does not know"
    );
    assert!(replies(&t.engine).is_empty());
    let page = t.engine.wiki.by_title("House plenum 2026-11-15").unwrap();
    restart(&mut t).await;
    let e = &t.engine;
    e.tick(at(2026, 11, 16, 10, 1)).await;
    // found again as its own: one section, not written again, answered once
    assert_eq!(copies(e).len(), 1);
    assert_eq!(
        e.wiki.by_title("House plenum 2026-11-15").unwrap().text,
        page.text
    );
    let f = filing_of(e, NOV15);
    assert!(f.created && !f.adopted && !f.ahead && !f.pending, "{f:?}");
    assert_eq!((reactions(e), replies(e).len()), (1, 1));
    // and an edit after that goes in as ever
    let anna = person("Anna").id;
    let body = SAMPLE.replace("bis 30.11.", "bis 15.12.");
    let later = at(2026, 11, 16, 10, 5);
    e.edited(&room(), "$m1", &anna, "Anna", &body, later, later)
        .await;
    assert!(copies(e)[0].text.contains("bis 15.12."));
    assert_eq!(replies(e).len(), 1);

    // the same for minutes of a day without a meeting: their page is made with the section
    // in it, the answer is lost, the bot restarts
    let mut t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    pages_made(&t.engine).await;
    let docs = t.engine.wiki.docs.lock().unwrap().len();
    *t.engine.wiki.lose_create.lock().unwrap() = true;
    let text = "Protokoll Hausplenum 3.11.\nBeschluss: x\ny\nz";
    t.engine
        .message(&room(), msg("$m2", "Anna", text, now), now)
        .await;
    restart(&mut t).await;
    let e = &t.engine;
    e.tick(at(2026, 11, 16, 10, 1)).await;
    e.tick(at(2026, 11, 16, 10, 2)).await;
    assert_eq!(
        e.wiki.docs.lock().unwrap().len(),
        docs + 1,
        "one page for the day"
    );
    let c = copies(e);
    assert_eq!(c.len(), 1, "{c:?}");
    assert_eq!(c[0].title, "House plenum 2026-11-03");
    let f = filing_of(e, "day:2026-11-03");
    assert!(f.created && !f.adopted && !f.ahead, "{f:?}");
}

#[tokio::test]
async fn the_reaction_comes_at_once_and_the_reply_with_the_section() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    *e.wiki.fail.lock().unwrap() = true;
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    e.tick(at(2026, 11, 16, 10, 1)).await;
    assert_eq!((reactions(e), replies(e).len()), (1, 0), "a sign of life");
    *e.wiki.fail.lock().unwrap() = false;
    e.tick(at(2026, 11, 16, 10, 2)).await;
    e.tick(at(2026, 11, 16, 10, 3)).await;
    assert_eq!((copies(e).len(), reactions(e), replies(e).len()), (1, 1, 1));
}

#[tokio::test]
async fn the_room_failing_is_retried_and_answers_once() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    *e.chat.fail.lock().unwrap() = true;
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    assert_eq!(copies(e).len(), 1, "the copy first");
    *e.chat.fail.lock().unwrap() = false;
    e.tick(at(2026, 11, 16, 10, 1)).await;
    e.tick(at(2026, 11, 16, 10, 2)).await;
    assert_eq!((copies(e).len(), reactions(e), replies(e).len()), (1, 1, 1));
}

#[tokio::test]
async fn a_repost_is_refused_and_a_second_message_joins_the_section() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    e.message(&room(), msg("$m2", "Anna", SAMPLE, now), now)
        .await;
    assert_eq!(copies(e).len(), 1);
    let r = replies(e);
    assert_eq!(r.len(), 2);
    assert!(r[1].contains("filed already"), "{}", r[1]);
    // part two, taken by Ben's !minutes as a reply
    let part2 = msg(
        "$m3",
        "Cara",
        "Teil 2\nAufgabe: Cara schreibt die Liste",
        now,
    );
    let a = take_reply(
        e,
        &person("Ben"),
        "!minutes",
        part2,
        at(2026, 11, 16, 11, 0),
    )
    .await;
    assert_eq!(a, "", "the thread says it");
    let c = copies(e);
    assert_eq!(c.len(), 1);
    assert!(
        c[0].text.contains("2 messages") && c[0].text.contains("Teil 2"),
        "{}",
        c[0].text
    );
    let st = e.state.lock().await;
    let f = &st.minutes.plenums["house"].filings["house#2026-11-15"];
    assert_eq!(f.messages[1].sender, "@cara:example.org");
    assert_eq!(f.messages[1].taken_by.as_deref(), Some("@ben:example.org"));
    assert_eq!(f.read.tasks.len(), 2);
}

#[tokio::test]
async fn a_day_in_the_message_that_was_not_used_is_said() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    // more than 60 days back: filed with the latest meeting
    let old = SAMPLE.replace("15.11.", "3.9.");
    e.message(&room(), msg("$m1", "Anna", &old, now), now).await;
    // a usable day
    let other = SAMPLE.replace("Hausplenum 15.11.", "Hausplenum 1.11.");
    e.message(&room(), msg("$m2", "Ben", &other, now), now)
        .await;
    let r = replies(e);
    assert_eq!(r.len(), 2, "{r:?}");
    assert!(r[0].contains("15 November 2026"), "{}", r[0]);
    assert!(
        r[0].contains("The day in the message (3.9.) was not used. Meant another meeting? Answer with `!minutes <day>`."),
        "{}",
        r[0]
    );
    assert!(!r[1].contains("was not used"), "{}", r[1]);
}

#[tokio::test]
async fn the_replies_say_when_a_meeting_has_several_minutes_messages() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    assert!(!replies(e)[0].contains("minutes messages"));
    let part2 = "Protokoll Teil 2\nAufgabe: Ben fragt\nx\ny";
    e.message(&room(), msg("$m2", "Ben", part2, now), now).await;
    let line = "This meeting has 2 minutes messages; all of them are on the page. To replace an earlier one, delete it or answer it with `!minutes undo`.";
    for reply in ["$re-0", "$re-1"] {
        let shown = e.chat.shown(reply).unwrap();
        assert!(shown.ends_with(line), "{reply}: {shown}");
    }
    e.redacted(&room(), "$m1", at(2026, 11, 16, 11, 0)).await;
    let shown = e.chat.shown("$re-1").unwrap();
    assert!(!shown.contains("minutes messages"), "{shown}");
}

#[tokio::test]
async fn minutes_without_a_meeting_are_filed_by_their_day() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 22, 18, 0);
    let body = "Minutes 20.11.\nA spontaneous meeting\nin the garden\nabout the party";
    e.message(&room(), msg("$m1", "Anna", body, now), now).await;
    let c = copies(e);
    assert_eq!(c[0].title, "House plenum 2026-11-20");
    let minutes = e.wiki.by_title("House plenum: Minutes").unwrap();
    assert_eq!(c[0].parent_id.as_deref(), Some(minutes.id.as_str()));
    assert!(
        replies(e)[0].contains("by their day, Friday 20 November 2026"),
        "{}",
        replies(e)[0]
    );
    assert!(e.state.lock().await.minutes.plenums["house"]
        .filings
        .contains_key("day:2026-11-20"));
}

#[tokio::test]
async fn undo_is_for_the_sender_the_taker_the_organizers_and_the_admins() {
    let mut p = plenum("house", "House plenum", "!house:example.org");
    p.organizers = HashSet::from(["@orga:example.org".try_into().unwrap()]);
    let t = setup(vec![p]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    let m1 = msg("$m1", "Anna", SAMPLE, now);
    e.message(&room(), m1.clone(), now).await;
    let later = at(2026, 11, 16, 10, 5);
    assert!(
        take_reply(e, &person("Ben"), "!minutes undo", m1.clone(), later)
            .await
            .starts_with("⛔")
    );
    // moving them is for the same people
    let a = take_reply(e, &person("Ben"), "!minutes 1.11.", m1.clone(), later).await;
    assert!(a.starts_with("⛔"), "{a}");
    assert!(e.state.lock().await.minutes.plenums["house"].filings[NOV15].has_active());
    for who in ["Anna", "Orga", "Admin"] {
        let a = take_reply(e, &person(who), "!minutes undo", m1.clone(), later).await;
        assert!(a.starts_with("↩️"), "{who}: {a}");
        assert!(copies(e).is_empty(), "the section off the page");
        // taken again with !minutes as a reply
        assert_eq!(
            take_reply(e, &person("Ben"), "!minutes", m1.clone(), later).await,
            ""
        );
        assert_eq!(copies(e).len(), 1);
    }
    // Ben took it last: he may withdraw it, by his latest without a reply too
    let cmd = crate::commands::parse_for("!minutes undo", &[]).unwrap();
    let a = e
        .answer(
            &room(),
            &person("Ben"),
            cmd,
            Origin::default(),
            later,
            Scope::Room,
        )
        .await;
    assert!(a[0].starts_with("↩️"), "{a:?}");
    // taken off the meeting's page each time, which stays
    assert!(e.wiki.deleted.lock().unwrap().is_empty());
    assert!(e.wiki.by_title("House plenum 2026-11-15").is_some());
    // each undo took the bot's mark off the message, each take put a new one on
    assert_eq!(e.chat.unreacted.lock().unwrap().len(), 4);
    assert_eq!(reactions(e), 4);
    assert!(e.chat.shown("$re-0").unwrap().starts_with("↩️ Withdrawn"));
}

#[tokio::test]
async fn switched_off_nothing_is_taken_and_the_commands_say_so() {
    let mut t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    t.engine.minutes.from_chat = false;
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    let a = take_reply(
        e,
        &person("Ben"),
        "!minutes",
        msg("$m1", "Anna", SAMPLE, now),
        now,
    )
    .await;
    assert!(a.contains("not switched on"), "{a}");
    let a = take_reply(
        e,
        &person("Anna"),
        "!minutes undo",
        msg("$m1", "Anna", SAMPLE, now),
        now,
    )
    .await;
    assert!(a.contains("not switched on"), "{a}");
    assert!(copies(e).is_empty() && replies(e).is_empty() && reactions(e) == 0);
    // !minutes alone is the overview, as before
    let cmd = crate::commands::parse_for("!minutes", &[]).unwrap();
    let a = e
        .answer(
            &room(),
            &person("Anna"),
            cmd,
            Origin::default(),
            now,
            Scope::Room,
        )
        .await;
    assert!(a[0].starts_with("📋 **House plenum**"), "{a:?}");
}

#[tokio::test]
async fn minutes_and_a_line_break_after_the_command() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    let body = format!("!minutes\n{SAMPLE}");
    let Some(Command::Take { key, when, text }) = crate::commands::parse_for(&body, &[]) else {
        panic!()
    };
    let mut this = msg("$c1", "Anna", "", now);
    this.body = text.clone().unwrap();
    let origin = Origin {
        this: Some(this),
        replied: None,
    };
    let cmd = Command::Take { key, when, text };
    let a = e
        .answer(&room(), &person("Anna"), cmd, origin, now, Scope::Room)
        .await;
    assert!(a.is_empty(), "{a:?}");
    assert_eq!(copies(e).len(), 1);
    assert!(copies(e)[0].text.contains("Beschluss: Räder ohne Schild"));
    assert!(!copies(e)[0].text.contains("!minutes"));
}

#[tokio::test]
async fn several_plenums_in_a_room_go_by_the_first_line() {
    let t = setup(vec![
        plenum("house", "House plenum", "!house:example.org"),
        plenum("garden", "Garden group", "!house:example.org"),
    ]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    assert!(copies(e).is_empty());
    assert!(replies(e)[0].contains("which plenum"), "{:?}", replies(e));
    let garden = SAMPLE.replace("Hausplenum", "Garden group");
    e.message(&room(), msg("$m2", "Anna", &garden, now), now)
        .await;
    assert_eq!(copies(e)[0].title, "Garden group 2026-11-15");
    let a = take_reply(
        e,
        &person("Ben"),
        "!minutes house",
        msg("$m1", "Anna", SAMPLE, now),
        now,
    )
    .await;
    assert_eq!(a, "");
    assert_eq!(copies(e).len(), 2);
}

#[tokio::test]
async fn the_bot_and_keep_accounts_are_never_taken_by_themselves() {
    let mut t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    t.engine.me = Some("@plenum-bot:example.org".try_into().unwrap());
    t.engine.keep = HashSet::from(["@calendar:example.org".try_into().unwrap()]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Plenum-bot", SAMPLE, now), now)
        .await;
    e.message(&room(), msg("$m2", "Calendar", SAMPLE, now), now)
        .await;
    assert!(copies(e).is_empty() && replies(e).is_empty());
    // someone may still file a keep account's message
    let a = take_reply(
        e,
        &person("Anna"),
        "!minutes",
        msg("$m2", "Calendar", SAMPLE, now),
        now,
    )
    .await;
    assert_eq!(a, "");
    assert_eq!(copies(e).len(), 1);
}

/// Changes the chat section as a person in the wiki would: `f` gets the minutes in it (not
/// its notice, not the rule that ends it).
fn edit_copy(e: &Engine<FakeWiki, FakeChat>, f: impl FnOnce(&mut String)) {
    let mut docs = e.wiki.docs.lock().unwrap();
    let (d, _) = (docs.iter_mut())
        .find(|(d, del)| !del && page::chat_section(&d.text).is_some())
        .unwrap();
    let s = page::chat_section(&d.text).unwrap();
    let mut body = d.text[s.body.clone()].to_owned();
    f(&mut body);
    d.text.replace_range(s.body, &body);
    d.untouched = false;
}

#[tokio::test]
async fn an_edit_is_followed_and_only_the_senders_newer_ones() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let posted = at(2026, 11, 16, 10, 12);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, posted), posted)
        .await;
    let anna = person("Anna").id;
    let fixed = SAMPLE.replace("Werkzeugregal", "Werkzeugregal und Leiter");
    let edited = at(2026, 11, 16, 10, 40);
    e.edited(&room(), "$m1", &anna, "Anna", &fixed, edited, edited)
        .await;
    let c = copies(e);
    assert_eq!(c.len(), 1);
    assert!(
        c[0].text.contains("Werkzeugregal und Leiter"),
        "{}",
        c[0].text
    );
    assert!(
        c[0].text.contains("at 10:12, edited at 10:40"),
        "{}",
        c[0].text
    );
    // the reply edited, nothing new
    assert_eq!(replies(e).len(), 1);
    assert_eq!(e.chat.edits.lock().unwrap().len(), 1);
    assert!(e
        .chat
        .shown("$re-0")
        .unwrap()
        .contains("Postponed (1): Werkzeugregal und Leiter"));
    assert!(e.chat.pinged.lock().unwrap().is_empty());
    let writes = *e.wiki.writes.lock().unwrap();

    // another account's edit, and an older one: nothing
    let ben = person("Ben").id;
    e.edited(
        &room(),
        "$m1",
        &ben,
        "Ben",
        "Protokoll\nweg\nweg\nweg",
        at(2026, 11, 16, 11, 0),
        edited,
    )
    .await;
    e.edited(
        &room(),
        "$m1",
        &anna,
        "Anna",
        SAMPLE,
        at(2026, 11, 16, 10, 30),
        edited,
    )
    .await;
    assert!(copies(e)[0].text.contains("und Leiter"));
    assert_eq!(*e.wiki.writes.lock().unwrap(), writes);
    assert_eq!(e.chat.edits.lock().unwrap().len(), 1);
    // an edit that drops the keyword keeps it taken
    let later = at(2026, 11, 16, 12, 0);
    e.edited(
        &room(),
        "$m1",
        &anna,
        "Anna",
        "Hausplenum 15.11.\nBeschluss: anders",
        later,
        later,
    )
    .await;
    assert!(copies(e)[0].text.contains("Beschluss: anders"));
}

#[tokio::test]
async fn minutes_as_a_reply_to_a_filed_message_follows_an_edit_the_bot_missed() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let posted = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, posted), posted)
        .await;
    // the message reads otherwise now (an edit the bot never saw)
    let now_reads = SAMPLE.replace("Werkzeugregal", "Werkzeugregal und Leiter");
    let later = at(2026, 11, 16, 11, 0);
    let a = take_reply(
        e,
        &person("Ben"),
        "!minutes",
        msg("$m1", "Anna", &now_reads, posted),
        later,
    )
    .await;
    assert_eq!(a, "📥 Updated from the message as it reads now.");
    let c = copies(e);
    assert_eq!(c.len(), 1);
    assert!(c[0].text.contains("und Leiter"), "{}", c[0].text);
    assert_eq!(replies(e).len(), 1, "the reply edited, not a second one");
    assert!(e
        .chat
        .shown("$re-0")
        .unwrap()
        .contains("Postponed (1): Werkzeugregal und Leiter"));
    {
        let st = e.state.lock().await;
        let f = &st.minutes.plenums["house"].filings[NOV15];
        assert_eq!(f.messages.len(), 1, "nothing filed twice");
        assert_eq!(f.read.postponed, ["Werkzeugregal und Leiter"]);
    }
    // the same text again: filed already
    let a = take_reply(
        e,
        &person("Ben"),
        "!minutes",
        msg("$m1", "Anna", &now_reads, posted),
        later,
    )
    .await;
    assert!(a.contains("filed already"), "{a}");
}

#[tokio::test]
async fn an_edit_that_makes_minutes_takes_the_message() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", "Hausplenum gestern", now), now)
        .await;
    assert!(copies(e).is_empty());
    let later = at(2026, 11, 16, 10, 5);
    e.edited(
        &room(),
        "$m1",
        &person("Anna").id,
        "Anna",
        SAMPLE,
        later,
        later,
    )
    .await;
    assert_eq!(copies(e).len(), 1);
    assert_eq!(
        e.chat.reactions.lock().unwrap()[0].1,
        "$m1",
        "the original's ID"
    );
}

fn filing_of(e: &Engine<FakeWiki, FakeChat>, key: &str) -> Filing {
    e.state.try_lock().unwrap().minutes.plenums["house"].filings[key].clone()
}

#[tokio::test]
async fn a_section_changed_in_the_wiki_keeps_its_lines_and_takes_the_messages_edits() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    // Ben works on the section in the wiki: a line changed, one added
    edit_copy(e, |t| {
        *t = t.replacen("zu voll", "viel zu voll", 1);
        t.push_str("\n\nAdded in the wiki by Ben.");
    });
    let anna = person("Anna").id;
    for (i, min) in [5, 6].into_iter().enumerate() {
        let at = at(2026, 11, 16, 10, min);
        let body = format!("{SAMPLE}\nNachtrag {i}").replace("bis 30.11.", "bis 15.12.");
        e.edited(&room(), "$m1", &anna, "Anna", &body, at, at).await;
    }
    // both are there: what Ben wrote, and Anna's edits of the lines he did not touch
    let c = copies(e);
    assert_eq!(c.len(), 1);
    for want in [
        "viel zu voll",
        "Added in the wiki by Ben.",
        "Nachtrag 1",
        "bis 15.12.",
    ] {
        assert!(c[0].text.contains(want), "{want}: {}", c[0].text);
    }
    for gone in ["Nachtrag 0", "bis 30.11."] {
        assert!(!c[0].text.contains(gone), "{gone}: {}", c[0].text);
    }
    // the new line is where it is in the message, not behind Ben's
    assert!(
        c[0].text.find("Nachtrag 1").unwrap() < c[0].text.find("Added in the wiki").unwrap(),
        "{}",
        c[0].text
    );
    // nobody is told twice and nothing is given up: the reply says the page is ahead (an
    // edit, which pings nobody), and so does the section's notice
    let f = filing_of(e, NOV15);
    assert!(f.ahead && !f.adopted);
    let r = replies(e);
    assert_eq!(r.len(), 1, "{r:?}");
    let shown = e.chat.shown("$re-0").unwrap();
    assert!(
        shown.contains("Changed in the wiki since: the page is the current text"),
        "{shown}"
    );
    assert!(
        c[0].text
            .lines()
            .nth(1)
            .unwrap()
            .contains("changed here since"),
        "{}",
        c[0].text
    );
    // the plenum's lists follow the page (the task as the message has it now, Ben's line)
    assert_eq!(f.read.tasks, ["Anna besorgt Schilder bis 15.12."]);
}

#[tokio::test]
async fn an_edit_of_a_line_changed_in_the_wiki_is_not_applied_and_said_once() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    edit_copy(e, |t| *t = t.replacen("im Januar", "im März (Ben)", 1));
    // Anna changes that very line, and another one
    let anna = person("Anna").id;
    let body = SAMPLE
        .replace("im Januar", "im Februar")
        .replace("bis 30.11.", "bis 15.12.");
    let at1 = at(2026, 11, 16, 10, 5);
    e.edited(&room(), "$m1", &anna, "Anna", &body, at1, at1)
        .await;
    let c = copies(e);
    assert!(
        c[0].text.contains("im März (Ben)"),
        "the wiki's stays: {}",
        c[0].text
    );
    assert!(!c[0].text.contains("im Februar"), "{}", c[0].text);
    assert!(
        c[0].text.contains("bis 15.12."),
        "the other change goes in: {}",
        c[0].text
    );
    // said once, with the line, as a reply of its own (it needs someone to act)
    let r = replies(e);
    assert_eq!(r.len(), 2, "{r:?}");
    assert!(r[1].starts_with("⚠️ Not carried into the wiki"), "{}", r[1]);
    assert!(
        r[1].contains("> Beschluss: Räder ohne Schild kommen im Februar in die Werkstatt."),
        "{}",
        r[1]
    );
    assert!(
        !r[1].contains("15.12"),
        "only the lines not carried: {}",
        r[1]
    );
    // the same edit again (delivered twice), ticks, a restart's retry: nothing more
    let page = e.wiki.by_title("House plenum 2026-11-15").unwrap().text;
    e.edited(&room(), "$m1", &anna, "Anna", &body, at1, at1)
        .await;
    for min in 6..40 {
        e.tick(at(2026, 11, 16, 10, min)).await;
    }
    assert_eq!(replies(e).len(), 2);
    assert_eq!(
        e.wiki.by_title("House plenum 2026-11-15").unwrap().text,
        page,
        "no write without a change"
    );
    // the lists follow the page: the decision as Ben wrote it
    let f = filing_of(e, NOV15);
    assert_eq!(
        f.read.decisions,
        ["Räder ohne Schild kommen im März (Ben) in die Werkstatt."]
    );
    // a later edit of the message elsewhere still goes in
    let body = format!("{body}\nNachtrag");
    let at2 = at(2026, 11, 16, 11, 0);
    e.edited(&room(), "$m1", &anna, "Anna", &body, at2, at2)
        .await;
    let c = copies(e);
    assert!(
        c[0].text.contains("Nachtrag") && c[0].text.contains("im März (Ben)"),
        "{}",
        c[0].text
    );
    assert_eq!(replies(e).len(), 2, "{:?}", replies(e));
}

#[tokio::test]
async fn a_change_in_the_wiki_is_noticed_without_an_event_and_reaches_the_lists() {
    // minutes of a meeting closed already: their decisions are in the lists at once
    let t = late_minutes_changed_in_the_wiki(|d, _| {
        let s = page::chat_section(&d.text).unwrap();
        let body = d.text[s.body.clone()].replacen("im Januar", "im März", 1);
        d.text.replace_range(s.body, &body);
        d.untouched = false;
    })
    .await;
    let e = &t.engine;
    let decisions = |e: &Engine<FakeWiki, FakeChat>| {
        let st = e.state.try_lock().unwrap();
        (st.plenums["house"].decisions.iter())
            .map(|d| d.text.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        decisions(e),
        ["Räder ohne Schild kommen im Januar in die Werkstatt."]
    );
    // nothing tells the bot; it reads the page again within a quarter of an hour
    for min in 1..=16 {
        let report = e.tick(at(2026, 11, 16, 12, min)).await;
        assert!(report.failed.is_empty() && report.unavailable.is_empty());
    }
    assert_eq!(
        decisions(e),
        ["Räder ohne Schild kommen im März in die Werkstatt."]
    );
    let d = e.wiki.by_title("House plenum: Decisions").unwrap().text;
    assert!(
        d.contains("im März") && d.contains("(updated 16 Nov 2026"),
        "{d}"
    );
    // the thread says where the current text is (an edit of the reply: no new message)
    assert_eq!(replies(e).len(), 1);
    assert!(e
        .chat
        .shown("$re-0")
        .unwrap()
        .contains("Changed in the wiki since"));
    // and the section's notice no longer lets the message pass for current; the line itself
    // was not touched
    let c = copies(e);
    assert!(
        c[0].text
            .lines()
            .nth(1)
            .unwrap()
            .contains("changed here since"),
        "{}",
        c[0].text
    );
    assert!(c[0].text.contains("im März"));
    // the page's box at a glance says what its minutes say now
    let page = e.wiki.by_title("House plenum 2026-11-15").unwrap().text;
    let glance = &page[page::box_range(&page).unwrap()];
    assert!(
        glance.contains("im März") && !glance.contains("im Januar"),
        "{glance}"
    );
    // from here on nothing is written while nothing changes (no loop on its own write)
    let writes = *e.wiki.writes.lock().unwrap();
    for hour in 13..20 {
        for min in [0, 15, 30, 45] {
            e.tick(at(2026, 11, 16, hour, min)).await;
        }
    }
    assert_eq!(*e.wiki.writes.lock().unwrap(), writes);
    assert_eq!(replies(e).len(), 1);
}

#[tokio::test]
async fn a_save_in_the_wiki_between_the_bots_read_and_its_write_is_not_overwritten() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    // Ben saves while the bot is between reading the page and writing the edit
    *e.wiki.race.lock().unwrap() = Some(("zu voll".to_owned(), "viel zu voll (Ben)".to_owned()));
    let anna = person("Anna").id;
    let body = SAMPLE.replace("bis 30.11.", "bis 15.12.");
    let at1 = at(2026, 11, 16, 10, 5);
    e.edited(&room(), "$m1", &anna, "Anna", &body, at1, at1)
        .await;
    // that write was not applied (the text it replaces was no longer there)
    let c = copies(e);
    assert!(
        c[0].text.contains("viel zu voll (Ben)") && c[0].text.contains("bis 30.11."),
        "{}",
        c[0].text
    );
    assert!(filing_of(e, NOV15).pending);
    // the next tick reads anew and carries the edit in, beside Ben's line
    let report = e.tick(at(2026, 11, 16, 10, 6)).await;
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    let c = copies(e);
    assert!(
        c[0].text.contains("viel zu voll (Ben)") && c[0].text.contains("bis 15.12."),
        "{}",
        c[0].text
    );
    assert!(!filing_of(e, NOV15).pending);
}

#[tokio::test]
async fn nothing_is_written_and_nothing_said_while_nothing_changes() {
    // (minutes of a meeting closed already: no close writes in between)
    let t = late_minutes_changed_in_the_wiki(|_, _| {}).await;
    let e = &t.engine;
    let now = at(2026, 11, 16, 12, 0);
    let (writes, docs) = (
        *e.wiki.writes.lock().unwrap(),
        e.wiki.docs.lock().unwrap().len(),
    );
    let page = e.wiki.by_title("House plenum 2026-11-15").unwrap().text;
    // the same message again (a sync that repeats), the same edit, hours of ticks
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    let anna = person("Anna").id;
    e.edited(&room(), "$m1", &anna, "Anna", SAMPLE, now, now)
        .await;
    let all = |e: &Engine<FakeWiki, FakeChat>| -> Vec<(String, String)> {
        (e.wiki.docs.lock().unwrap().iter())
            .map(|(d, _)| (d.title.clone(), d.text.clone()))
            .collect()
    };
    let before = all(e);
    for hour in 12..18 {
        for min in (1..60).step_by(7) {
            let report = e.tick(at(2026, 11, 16, hour, min)).await;
            assert!(report.failed.is_empty() && report.unavailable.is_empty());
        }
    }
    // (the overview is rewritten for the lists the minutes changed: once, not again)
    for (b, a) in before.iter().zip(all(e)) {
        if b.0 != "House plenum: Overview" {
            assert_eq!(*b, a, "changed by itself");
        }
    }
    assert!(*e.wiki.writes.lock().unwrap() <= writes + 1);
    assert_eq!(e.wiki.docs.lock().unwrap().len(), docs);
    assert_eq!(
        e.wiki.by_title("House plenum 2026-11-15").unwrap().text,
        page
    );
    assert_eq!(replies(e).len(), 1);
    assert_eq!(reactions(e), 1);
    let f = filing_of(e, NOV15);
    assert!(!f.ahead && !f.adopted && !f.pending);
}

#[tokio::test]
async fn a_write_whose_answer_was_lost_is_still_the_bots() {
    for read_back in [false, true] {
        let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
        let e = &t.engine;
        pages_made(e).await;
        let now = at(2026, 11, 16, 10, 0);
        e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
            .await;
        // the write lands, its answer (or the read after it) does not
        if read_back {
            *e.wiki.lose_read_back.lock().unwrap() = true;
        } else {
            *e.wiki.lose_answer.lock().unwrap() = true;
        }
        let anna = person("Anna").id;
        let first = SAMPLE.replace("Werkzeugregal", "Werkzeugregal und Leiter");
        let at1 = at(2026, 11, 16, 10, 5);
        e.edited(&room(), "$m1", &anna, "Anna", &first, at1, at1)
            .await;
        assert!(copies(e)[0].text.contains("und Leiter"));
        e.tick(at(2026, 11, 16, 10, 6)).await;
        let second = first.replace("im Januar", "im Februar");
        let at2 = at(2026, 11, 16, 10, 10);
        e.edited(&room(), "$m1", &anna, "Anna", &second, at2, at2)
            .await;
        let c = copies(e);
        assert!(
            c[0].text.contains("im Februar"),
            "read_back {read_back}: {}",
            c[0].text
        );
        let st = e.state.lock().await;
        assert!(!st.minutes.plenums["house"].filings[NOV15].adopted);
        drop(st);
        assert!(!replies(e).iter().any(|r| r == ADOPTED), "{:?}", replies(e));
    }
}

#[tokio::test]
async fn a_section_deleted_in_the_wiki_is_not_made_again() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    // someone deletes the section from the page
    edit_page(e, "House plenum 2026-11-15", |t| {
        let r = page::chat_section(t).unwrap();
        t.replace_range(r.range, "");
    });
    let later = at(2026, 11, 16, 10, 5);
    let body = format!("{SAMPLE}\nNachtrag");
    e.edited(
        &room(),
        "$m1",
        &person("Anna").id,
        "Anna",
        &body,
        later,
        later,
    )
    .await;
    e.tick(at(2026, 11, 16, 10, 6)).await;
    assert!(copies(e).is_empty());
    assert!(e.state.lock().await.minutes.plenums["house"].filings["house#2026-11-15"].adopted);
}

#[tokio::test]
async fn a_page_archived_in_the_wiki_is_left_alone_and_followed_again_when_it_is_back() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 15, 22, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    let id = copies(e)[0].id.clone();
    {
        let mut docs = e.wiki.docs.lock().unwrap();
        let (d, _) = docs.iter_mut().find(|(d, _)| d.id == id).unwrap();
        d.archived = true;
    }
    let anna = person("Anna").id;
    let at1 = at(2026, 11, 15, 22, 30);
    let edited = SAMPLE.replace("im Januar", "im Februar");
    e.edited(&room(), "$m1", &anna, "Anna", &edited, at1, at1)
        .await;
    let report = e.tick(at(2026, 11, 15, 22, 31)).await;
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert!(report.unavailable.is_empty(), "{:?}", report.unavailable);
    // not written (Outline would refuse it with a 403 at every tick)
    assert!(doc_by_id(e, &id).unwrap().text.contains("im Januar"));
    let f = filing_of(e, NOV15);
    assert!(f.away && !f.adopted && !f.pending, "{f:?}");
    assert_eq!(replies(e).iter().filter(|r| *r == AWAY).count(), 1);
    // the edit is what is read for the plenum's lists meanwhile (the meeting is still open)
    assert!(
        f.read.decisions.iter().any(|d| d.contains("im Februar")),
        "{:?}",
        f.read
    );
    // nothing is tried while it is archived, and the thread is not told again
    for min in 32..59 {
        let report = e.tick(at(2026, 11, 15, 22, min)).await;
        assert!(report.failed.is_empty(), "{:?}", report.failed);
    }
    assert!(doc_by_id(e, &id).unwrap().text.contains("im Januar"));
    assert_eq!(replies(e).iter().filter(|r| *r == AWAY).count(), 1);
    // restored (an archive by mistake): the section follows its message again
    {
        let mut docs = e.wiki.docs.lock().unwrap();
        let (d, _) = docs.iter_mut().find(|(d, _)| d.id == id).unwrap();
        d.archived = false;
    }
    for min in 0..20 {
        let report = e.tick(at(2026, 11, 15, 23, min)).await;
        assert!(report.failed.is_empty(), "{:?}", report.failed);
    }
    let page = doc_by_id(e, &id).unwrap().text;
    assert!(
        page.contains("im Februar") && !page.contains("im Januar"),
        "{page}"
    );
    let f = filing_of(e, NOV15);
    assert!(!f.away && !f.adopted && !f.ahead && !f.pending, "{f:?}");
    assert!(!e
        .chat
        .shown("$re-0")
        .unwrap()
        .contains("archived or deleted"));
}

#[tokio::test]
async fn an_edit_while_the_page_is_archived_counts_for_the_lists_also_when_the_page_was_ahead() {
    // the thread is told the edit still counts for the plenum's lists (AWAY); it must, also
    // when people had changed the section before the page was archived
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 15, 22, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    edit_copy(e, |t| t.push_str("\n\nAdded in the wiki by Ben."));
    e.tick(at(2026, 11, 15, 22, 20)).await;
    assert!(filing_of(e, NOV15).ahead);
    let id = copies(e)[0].id.clone();
    {
        let mut docs = e.wiki.docs.lock().unwrap();
        let (d, _) = docs.iter_mut().find(|(d, _)| d.id == id).unwrap();
        d.archived = true;
    }
    let anna = person("Anna").id;
    let at1 = at(2026, 11, 15, 22, 30);
    let edited = SAMPLE.replace("im Januar", "im Februar");
    e.edited(&room(), "$m1", &anna, "Anna", &edited, at1, at1)
        .await;
    e.tick(at(2026, 11, 15, 22, 31)).await;
    let f = filing_of(e, NOV15);
    assert!(f.away, "{f:?}");
    assert_eq!(replies(e).iter().filter(|r| *r == AWAY).count(), 1);
    assert!(
        f.read.decisions.iter().any(|d| d.contains("im Februar")),
        "{:?}",
        f.read
    );
    // and at the close
    for hour in 9..11 {
        for min in 0..60 {
            e.tick(at(2026, 11, 16, hour, min)).await;
        }
    }
    assert!(closed(e, NOV15));
    let decisions = decisions_of(e);
    assert!(
        decisions.iter().any(|d| d.contains("im Februar")),
        "{decisions:?}"
    );
}

#[tokio::test]
async fn a_deleted_message_is_withdrawn() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    let part2 = "Protokoll Teil 2\nAufgabe: Ben fragt\nx\ny";
    e.message(&room(), msg("$m2", "Ben", part2, now), now).await;
    assert_eq!(copies(e).len(), 1);
    e.redacted(&room(), "$m2", now).await;
    let c = copies(e);
    assert_eq!(c.len(), 1, "still there for the first message");
    assert!(!c[0].text.contains("Teil 2"), "{}", c[0].text);
    assert!(e.chat.shown("$re-1").unwrap().starts_with("↩️ Withdrawn"));
    e.redacted(&room(), "$m1", now).await;
    assert!(copies(e).is_empty(), "off the page");
    assert!(e.wiki.deleted.lock().unwrap().is_empty(), "the page stays");
    assert!(e.chat.shown("$re-0").unwrap().starts_with("↩️ Withdrawn"));
    // a deletion of something else changes nothing
    e.redacted(&room(), "$other", now).await;
    assert_eq!(replies(e).len(), 2);
}

/// Minutes filed after an empty close (their decisions are in the lists at once), then
/// their copy changed in the wiki by `change` (the copy and whether it is in the trash).
async fn late_minutes_changed_in_the_wiki(change: impl FnOnce(&mut Doc, &mut bool)) -> T {
    let mut t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    t.engine.minutes.wait_days = 0;
    let e = &t.engine;
    pages_made(e).await;
    e.tick(at(2026, 11, 16, 9, 0)).await;
    e.tick(at(2026, 11, 16, 9, 1)).await;
    let now = at(2026, 11, 16, 12, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    assert_eq!(e.state.lock().await.plenums["house"].decisions.len(), 1);
    {
        let mut docs = e.wiki.docs.lock().unwrap();
        let (d, del) = (docs.iter_mut())
            .find(|(d, _)| page::chat_section(&d.text).is_some())
            .unwrap();
        change(d, del);
    }
    t
}

/// The withdrawal took the decisions out of the lists and said so in the thread.
async fn withdrawn_from_the_lists(e: &Engine<FakeWiki, FakeChat>) {
    let st = e.state.lock().await;
    let ps = &st.plenums["house"];
    assert!(
        ps.decisions.is_empty() && ps.open_tasks.is_empty(),
        "{ps:?}"
    );
    drop(st);
    let d = e.wiki.by_title("House plenum: Decisions").unwrap().text;
    assert!(d.contains("(withdrawn 16 Nov 2026, "), "{d}");
    assert!(e.chat.shown("$re-0").unwrap().starts_with("↩️ Withdrawn"));
}

#[tokio::test]
async fn the_lines_people_wrote_in_a_section_stay_when_its_message_is_deleted() {
    let t = late_minutes_changed_in_the_wiki(|d, _| {
        d.text = d.text.replacen(
            "Vertagt: Werkzeugregal",
            "Vertagt: Werkzeugregal\n\nAdded in the wiki by Ben.",
            1,
        );
        d.text = d
            .text
            .replacen("Namensschild.", "Namensschild (Ben: aus Holz).", 1);
        d.untouched = false;
    })
    .await;
    let e = &t.engine;
    e.redacted(&room(), "$m1", at(2026, 11, 16, 13, 0)).await;
    let report = e.tick(at(2026, 11, 16, 13, 1)).await;
    assert!(report.failed.is_empty() && report.unavailable.is_empty());
    // what the sender took back in Matrix is off the page; the line a person added and the
    // line a person changed stay, as the page's own text: no chat section any more (nothing
    // claims a message is behind it), nothing in the trash
    assert!(copies(e).is_empty());
    let page = e.wiki.by_title("House plenum 2026-11-15").unwrap().text;
    assert!(
        page.contains("Added in the wiki by Ben.") && page.contains("(Ben: aus Holz)"),
        "{page}"
    );
    for gone in [
        "Beschluss: Räder",
        "Aufgabe: Anna",
        "Vertagt: Werkzeugregal",
        "Anwesend",
    ] {
        assert!(!page.contains(gone), "{gone} is still on the page: {page}");
    }
    assert!(
        page.contains("posted in Matrix and withdrawn there"),
        "{page}"
    );
    assert!(!page.contains(page::SECTION_MARK), "{page}");
    assert!(e.wiki.deleted.lock().unwrap().is_empty());
    withdrawn_from_the_lists(e).await;
    // the thread says the text is still in the wiki
    assert!(e
        .chat
        .shown("$re-0")
        .unwrap()
        .contains("The lines people changed or added on the wiki page are kept there"));
}

#[tokio::test]
async fn an_archived_page_stays_at_undo_and_fails_no_tick() {
    let t = late_minutes_changed_in_the_wiki(|d, _| d.archived = true).await;
    let e = &t.engine;
    let m1 = msg("$m1", "Anna", SAMPLE, at(2026, 11, 16, 12, 0));
    let a = take_reply(
        e,
        &person("Anna"),
        "!minutes undo",
        m1,
        at(2026, 11, 16, 13, 0),
    )
    .await;
    assert!(a.starts_with("↩️"), "{a}");
    let report = e.tick(at(2026, 11, 16, 13, 1)).await;
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert!(report.unavailable.is_empty(), "{:?}", report.unavailable);
    assert_eq!(copies(e).len(), 1, "left as it is");
    assert!(e.wiki.deleted.lock().unwrap().is_empty());
    withdrawn_from_the_lists(e).await;
}

#[tokio::test]
async fn minutes_withdrawn_while_their_page_is_archived_come_off_it_when_it_is_back() {
    // decisions 13 and 14 together: the page is waited for, and what the sender withdrew
    // does not come back with it
    let t = late_minutes_changed_in_the_wiki(|d, _| d.archived = true).await;
    let e = &t.engine;
    let id = copies(e)[0].id.clone();
    e.redacted(&room(), "$m1", at(2026, 11, 16, 13, 0)).await;
    let report = e.tick(at(2026, 11, 16, 13, 1)).await;
    assert!(report.failed.is_empty() && report.unavailable.is_empty());
    assert_eq!(copies(e).len(), 1, "left as it is while archived");
    withdrawn_from_the_lists(e).await;
    {
        let mut docs = e.wiki.docs.lock().unwrap();
        let (d, _) = docs.iter_mut().find(|(d, _)| d.id == id).unwrap();
        d.archived = false;
    }
    for min in 2..40 {
        let report = e.tick(at(2026, 11, 16, 13, min)).await;
        assert!(report.failed.is_empty(), "{:?}", report.failed);
    }
    // restored: the withdrawn message's lines are off the page, nothing says it is there
    assert!(copies(e).is_empty(), "{:?}", copies(e));
    let page = doc_by_id(e, &id).unwrap().text;
    assert!(!page.contains("Beschluss: Räder"), "{page}");
    withdrawn_from_the_lists(e).await;
    // and the same message taken again is a section of the page again, followed
    let m1 = msg("$m1", "Anna", SAMPLE, at(2026, 11, 16, 12, 0));
    take_reply(e, &person("Anna"), "!minutes", m1, at(2026, 11, 16, 14, 0)).await;
    e.tick(at(2026, 11, 16, 14, 1)).await;
    assert_eq!(copies(e).len(), 1);
    let f = filing_of(e, NOV15);
    assert!(f.created && !f.adopted && !f.away, "{f:?}");
}

#[tokio::test]
async fn a_page_trashed_in_the_wiki_is_not_deleted_again() {
    let t = late_minutes_changed_in_the_wiki(|_, del| *del = true).await;
    let e = &t.engine;
    e.redacted(&room(), "$m1", at(2026, 11, 16, 13, 0)).await;
    let report = e.tick(at(2026, 11, 16, 13, 1)).await;
    assert!(report.failed.is_empty() && report.unavailable.is_empty());
    assert!(
        e.wiki.deleted.lock().unwrap().is_empty(),
        "nothing to delete"
    );
    withdrawn_from_the_lists(e).await;
}

fn closed(e: &Engine<FakeWiki, FakeChat>, id: &str) -> bool {
    let st = e.state.try_lock().unwrap();
    st.plenums["house"].meetings[id].close.done
}

fn edit_page(e: &Engine<FakeWiki, FakeChat>, title: &str, f: impl FnOnce(&mut String)) {
    let mut docs = e.wiki.docs.lock().unwrap();
    let (d, _) = docs
        .iter_mut()
        .find(|(d, del)| !del && d.title == title)
        .unwrap();
    f(&mut d.text);
    d.untouched = false; // an edit in Outline sets updatedAt
}

async fn top(e: &Engine<FakeWiki, FakeChat>, text: &str, now: DateTime<Utc>) {
    let cmd = crate::commands::parse_for(&format!("!top {text}"), &[]).unwrap();
    e.command(&room(), &person("Anna"), cmd, now).await;
}

const NOV15: &str = "house#2026-11-15";

#[tokio::test]
async fn an_empty_page_waits_for_minutes_with_one_nudge_then_closes_as_before() {
    for quiet in [false, true] {
        let mut p = plenum("house", "House plenum", "!house:example.org");
        if quiet {
            p.messages = Messages::Quiet;
        }
        let t = setup(vec![p]);
        let e = &t.engine;
        pages_made(e).await;
        e.tick(at(2026, 11, 16, 9, 0)).await; // 12 hours after the end
        e.tick(at(2026, 11, 16, 9, 1)).await;
        assert!(!closed(e, NOV15), "waits");
        let reads = *e.wiki.writes.lock().unwrap();
        e.tick(at(2026, 11, 17, 20, 59)).await;
        let nudges = |e: &Engine<FakeWiki, FakeChat>| {
            e.chat
                .kinds()
                .iter()
                .filter(|k| **k == Notice::MinutesMissing)
                .count()
        };
        assert_eq!(nudges(e), 0);
        e.tick(at(2026, 11, 17, 21, 0)).await; // two days after the end
        e.tick(at(2026, 11, 18, 21, 0)).await;
        assert_eq!(nudges(e), if quiet { 0 } else { 1 }, "quiet {quiet}");
        if !quiet {
            let text = e.chat.texts().last().unwrap().clone();
            assert!(
                text.starts_with(
                    "📝 No minutes for **House plenum** on Sunday, 15 November 2026 at 19:00 yet"
                ),
                "{text}"
            );
            assert!(text.contains("https://wiki.test/doc/house-plenum-2026-11-15"));
        }
        assert_eq!(
            *e.wiki.writes.lock().unwrap(),
            reads,
            "waiting writes nothing"
        );
        e.tick(at(2026, 11, 22, 20, 59)).await;
        assert!(!closed(e, NOV15));
        e.tick(at(2026, 11, 22, 21, 0)).await; // seven days: the result box
        e.tick(at(2026, 11, 22, 21, 1)).await; // closed empty, as before
        assert!(closed(e, NOV15));
        if !quiet {
            // full: the (empty) page as the minutes message
            let last = e.chat.texts().last().unwrap().clone();
            assert!(last.starts_with("📋 **Minutes of House plenum**"), "{last}");
        }
    }
}

#[tokio::test]
async fn without_waiting_and_with_a_result_it_closes_at_the_usual_time() {
    let mut t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    t.engine.minutes.wait_days = 0;
    pages_made(&t.engine).await;
    t.engine.tick(at(2026, 11, 16, 9, 0)).await;
    t.engine.tick(at(2026, 11, 16, 9, 1)).await;
    assert!(closed(&t.engine, NOV15), "wait_days 0: as before");

    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    edit_page(e, "House plenum 2026-11-15", |t| {
        t.push_str("\nDecision: Kompost kommt.\n")
    });
    e.tick(at(2026, 11, 16, 9, 0)).await;
    e.tick(at(2026, 11, 16, 9, 1)).await;
    assert!(closed(e, NOV15), "a page with a result");
}

#[tokio::test]
async fn minutes_after_the_end_close_the_meeting_with_them() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    top(e, "Werkzeugregal", at(2026, 11, 13, 10, 0)).await;
    top(e, "Garten", at(2026, 11, 13, 10, 0)).await;
    edit_page(e, "House plenum 2026-11-15", |t| {
        t.push_str("\n- [ ] Ben: Tonne kaufen\n")
    });
    let texts_before = e.chat.texts().len();
    let now = at(2026, 11, 15, 22, 0); // after the end, before the closing time
    let body = format!("{SAMPLE}\nVertagt: Kellerlicht");
    e.message(&room(), msg("$m1", "Anna", &body, now), now)
        .await;
    assert!(!closed(e, NOV15));
    // an hour without a change first: the usual typo edits still reach the page
    e.tick(at(2026, 11, 15, 22, 1)).await;
    e.tick(at(2026, 11, 15, 22, 59)).await;
    assert!(!closed(e, NOV15));
    assert!(!page::has_box(
        &e.wiki.by_title("House plenum 2026-11-15").unwrap().text
    ));
    e.tick(at(2026, 11, 15, 23, 0)).await; // the result box
    e.tick(at(2026, 11, 15, 23, 1)).await; // closed
    assert!(closed(e, NOV15));
    let page = e.wiki.by_title("House plenum 2026-11-15").unwrap();
    // the minutes are a section of the page, below the box; no link to a copy
    let r = page::chat_section(&page.text).expect("the section");
    assert!(
        page.text.find(page::BOX_TITLE).unwrap() < r.range.start,
        "{}",
        page.text
    );
    assert!(!page.text.contains("Chat minutes as of"), "{}", page.text);
    assert!(
        page.text.contains("📝 In the chat minutes: Garten"),
        "{}",
        page.text
    );
    assert!(
        page.text
            .contains("⏭️ On the next page: Werkzeugregal (postponed), Kellerlicht (postponed)"),
        "{}",
        page.text
    );
    assert!(
        page.text.contains("✅ Decided: Räder ohne Schild"),
        "{}",
        page.text
    );
    let decisions = e.wiki.by_title("House plenum: Decisions").unwrap();
    assert!(
        decisions
            .text
            .contains("* Räder ohne Schild kommen im Januar in die Werkstatt."),
        "{}",
        decisions.text
    );
    {
        let st = e.state.lock().await;
        let ps = &st.plenums["house"];
        let tasks: Vec<&str> = ps.open_tasks.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(
            tasks,
            ["Ben: Tonne kaufen", "Anna besorgt Schilder bis 30.11."]
        );
        let headings: Vec<&str> = ps.open_topics.iter().map(|t| t.heading.as_str()).collect();
        assert_eq!(headings, ["### Werkzeugregal", "### Kellerlicht"]);
    }
    // nothing more in the room: the minutes are there already
    assert_eq!(e.chat.texts().len(), texts_before);
    assert!(!e.chat.kinds().contains(&Notice::Summary));
    // the next page has only the postponed topics
    e.tick(at(2026, 11, 28, 19, 0)).await;
    let next = e.wiki.by_title("House plenum 2026-12-01").unwrap();
    assert!(
        next.text.contains("### Werkzeugregal") && next.text.contains("### Kellerlicht"),
        "{}",
        next.text
    );
    assert!(!next.text.contains("### Garten"));
    assert!(next.text.contains("Anna besorgt Schilder"));
}

fn decisions_of(e: &Engine<FakeWiki, FakeChat>) -> Vec<String> {
    let st = e.state.try_lock().unwrap();
    (st.plenums["house"].decisions.iter())
        .map(|d| d.text.clone())
        .collect()
}

#[tokio::test]
async fn the_box_of_a_closed_page_follows_its_late_minutes_unless_people_changed_it() {
    // closed with nothing on the page; then minutes come from the chat
    let t = late_minutes_changed_in_the_wiki(|_, _| {}).await;
    let e = &t.engine;
    let glance = |e: &Engine<FakeWiki, FakeChat>| {
        let page = e.wiki.by_title("House plenum 2026-11-15").unwrap().text;
        let range = page::box_range(&page).expect("the box");
        assert!(range.end < page.find(page::SECTION_MARK).unwrap_or(page.len()));
        page[range].to_owned()
    };
    let g = glance(e);
    assert!(!g.contains("Nothing was written down"), "{g}");
    assert!(
        g.contains("Räder ohne Schild kommen im Januar in die Werkstatt."),
        "{g}"
    );
    assert!(g.contains("Anna besorgt Schilder"), "{g}");
    // an edit of the message: the box follows (one box, never two)
    let anna = person("Anna").id;
    let body = SAMPLE.replace("im Januar", "im Februar");
    let at1 = at(2026, 11, 16, 12, 10);
    e.edited(&room(), "$m1", &anna, "Anna", &body, at1, at1)
        .await;
    let g = glance(e);
    assert!(g.contains("im Februar") && !g.contains("im Januar"), "{g}");
    let page = e.wiki.by_title("House plenum 2026-11-15").unwrap().text;
    assert_eq!(page.matches(page::BOX_TITLE).count(), 1, "{page}");
    // the box is not read as minutes: the decision is in the lists once
    assert_eq!(
        decisions_of(e),
        ["Räder ohne Schild kommen im Februar in die Werkstatt."]
    );
    // someone corrects the box by hand: it is theirs from then on
    edit_page(e, "House plenum 2026-11-15", |t| {
        *t = t.replacen("im Februar", "im Februar (siehe Aushang)", 1);
    });
    let body = SAMPLE.replace("im Januar", "im April");
    let at2 = at(2026, 11, 16, 12, 20);
    e.edited(&room(), "$m1", &anna, "Anna", &body, at2, at2)
        .await;
    let g = glance(e);
    assert!(
        g.contains("im Februar (siehe Aushang)") && !g.contains("im April"),
        "{g}"
    );
    // (the section and the lists follow the message all the same)
    assert!(copies(e)[0].text.contains("im April"));
    assert_eq!(
        decisions_of(e),
        ["Räder ohne Schild kommen im April in die Werkstatt."]
    );
}

#[tokio::test]
async fn the_box_of_a_closed_page_is_as_before_when_its_late_minutes_are_withdrawn() {
    let t = late_minutes_changed_in_the_wiki(|_, _| {}).await;
    let e = &t.engine;
    e.redacted(&room(), "$m1", at(2026, 11, 16, 13, 0)).await;
    let page = e.wiki.by_title("House plenum 2026-11-15").unwrap().text;
    let g = &page[page::box_range(&page).unwrap()];
    assert!(
        g.contains("Nothing was written down") && !g.contains("Räder"),
        "{g}"
    );
    assert!(copies(e).is_empty());
    withdrawn_from_the_lists(e).await;
}

#[tokio::test]
async fn a_close_reads_the_section_as_the_wiki_has_it() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 15, 22, 0); // after the end, before the closing time
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    // Ben corrects the decision on the page and adds a task, a minute before the close
    e.tick(at(2026, 11, 15, 22, 30)).await;
    edit_copy(e, |t| {
        *t = t.replacen("im Januar", "im März", 1);
        t.push_str("\n\nAufgabe: Cara tauscht die Lampe");
    });
    e.tick(at(2026, 11, 15, 23, 0)).await;
    e.tick(at(2026, 11, 15, 23, 1)).await;
    assert!(closed(e, NOV15));
    // the lists have the page's text, once, and nothing of the message's older one
    assert_eq!(
        decisions_of(e),
        ["Räder ohne Schild kommen im März in die Werkstatt."]
    );
    let st = e.state.lock().await;
    let tasks = open_tasks(&st);
    drop(st);
    assert!(
        tasks.iter().any(|t| t.starts_with("Cara tauscht")),
        "{tasks:?}"
    );
    assert!(
        tasks.iter().any(|t| t.starts_with("Anna besorgt")),
        "{tasks:?}"
    );
    let page = e.wiki.by_title("House plenum 2026-11-15").unwrap().text;
    let glance = &page[..page.find(page::SECTION_MARK).unwrap()];
    assert!(
        glance.contains("im März") && !glance.contains("im Januar"),
        "{glance}"
    );
    let d = e.wiki.by_title("House plenum: Decisions").unwrap().text;
    assert!(d.contains("im März") && !d.contains("im Januar"), "{d}");
    // the thread and the section's notice say where the current text is; nothing more
    // changes after that
    for min in 2..20 {
        e.tick(at(2026, 11, 15, 23, min)).await;
    }
    assert_eq!(replies(e).len(), 1);
    assert!(e
        .chat
        .shown("$re-0")
        .unwrap()
        .contains("Changed in the wiki since"));
    let f = filing_of(e, NOV15);
    assert!(f.ahead && !f.adopted && !f.pending);
    assert!(copies(e)[0].text.contains("changed here since"));
    assert_eq!(
        decisions_of(e),
        ["Räder ohne Schild kommen im März in die Werkstatt."]
    );
    let d = e.wiki.by_title("House plenum: Decisions").unwrap().text;
    assert!(!d.contains("(updated"), "{d}");
}

#[tokio::test]
async fn a_section_dissolved_in_the_wiki_is_the_pages_own_text() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 15, 22, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    // someone takes the notice away and works the text into the page
    edit_page(e, "House plenum 2026-11-15", |t| {
        let s = page::chat_section(t).unwrap();
        let body = t[s.body.clone()].replacen("im Januar", "im März", 1);
        t.replace_range(s.range, &body);
    });
    e.tick(at(2026, 11, 15, 22, 20)).await;
    let f = filing_of(e, NOV15);
    assert!(f.adopted && !f.pending, "{f:?}");
    // nobody is pinged; the reply says the page is the minutes now
    assert_eq!(replies(e).len(), 1);
    let shown = e.chat.shown("$re-0").unwrap();
    assert!(
        shown.contains("no section of the wiki page any more"),
        "{shown}"
    );
    // an edit of the message no longer reaches the wiki: said once, as a reply
    let anna = person("Anna").id;
    for min in [30, 31] {
        let at = at(2026, 11, 15, 22, min);
        let body = format!("{SAMPLE}\nNachtrag {min}");
        e.edited(&room(), "$m1", &anna, "Anna", &body, at, at).await;
    }
    let r = replies(e);
    assert_eq!(r.len(), 2, "{r:?}");
    assert_eq!(r[1], ADOPTED);
    let page = e.wiki.by_title("House plenum 2026-11-15").unwrap().text;
    assert!(
        !page.contains("Nachtrag") && page.contains("im März"),
        "{page}"
    );
    assert!(copies(e).is_empty());
    // the close reads the text with the page, once
    for min in 31..=33 {
        e.tick(at(2026, 11, 15, 23, min)).await;
    }
    assert!(closed(e, NOV15));
    assert_eq!(
        decisions_of(e),
        ["Räder ohne Schild kommen im März in die Werkstatt."]
    );
}

#[tokio::test]
async fn minutes_of_a_meeting_whose_page_is_archived_get_a_page_of_their_day() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    {
        let mut docs = e.wiki.docs.lock().unwrap();
        let (d, _) = (docs.iter_mut())
            .find(|(d, _)| d.title == "House plenum 2026-11-15")
            .unwrap();
        d.archived = true;
    }
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    let c = copies(e);
    assert_eq!(c.len(), 1, "{c:?}");
    assert!(!c[0].archived && c[0].text.contains("Beschluss: Räder"));
    let f = filing_of(e, NOV15);
    assert!(f.created && f.day_page && !f.adopted, "{f:?}");
    assert_eq!(replies(e).len(), 1);
}

#[tokio::test]
async fn several_messages_and_the_wiki_each_change_their_own_lines() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    let part2 = "Protokoll Teil 2\nAufgabe: Ben fragt den Hausmeister\nBeschluss: Der Keller wird gestrichen";
    e.message(&room(), msg("$m2", "Ben", part2, now), now).await;
    // the wiki changes a line of the first message's part
    edit_copy(e, |t| *t = t.replacen("im Januar", "im März", 1));
    // the second message is edited, then the first one elsewhere
    let (anna, ben) = (person("Anna").id, person("Ben").id);
    let at1 = at(2026, 11, 16, 10, 5);
    let edited2 = part2.replace("gestrichen", "gestrichen (weiß)");
    e.edited(&room(), "$m2", &ben, "Ben", &edited2, at1, at1)
        .await;
    let at2 = at(2026, 11, 16, 10, 6);
    let edited1 = SAMPLE.replace("bis 30.11.", "bis 15.12.");
    e.edited(&room(), "$m1", &anna, "Anna", &edited1, at2, at2)
        .await;
    let c = copies(e);
    assert_eq!(c.len(), 1);
    for want in ["im März", "gestrichen (weiß)", "bis 15.12.", "Teil 2"] {
        assert!(c[0].text.contains(want), "{want}: {}", c[0].text);
    }
    assert!(!c[0].text.contains("im Januar") && !c[0].text.contains("bis 30.11."));
    assert_eq!(
        replies(e).len(),
        2,
        "one reply each, nothing more: {:?}",
        replies(e)
    );
    // read: each message's lines, with the wiki's change
    let f = filing_of(e, NOV15);
    assert_eq!(
        f.read.decisions,
        [
            "Räder ohne Schild kommen im März in die Werkstatt.",
            "Der Keller wird gestrichen (weiß)"
        ]
    );
    assert_eq!(
        f.read.tasks,
        [
            "Anna besorgt Schilder bis 15.12.",
            "Ben fragt den Hausmeister"
        ]
    );
    // the first message is withdrawn: its part comes out of the section; the line a person
    // changed in the wiki stays on the page, under the withdrawn notice, and counts no more
    e.redacted(&room(), "$m1", at(2026, 11, 16, 11, 0)).await;
    let c = copies(e);
    assert_eq!(c.len(), 1, "the second message's section stays");
    let section = nov15_body(e);
    assert!(
        section.contains("gestrichen (weiß)") && section.contains("Ben fragt den Hausmeister"),
        "{section}"
    );
    for gone in [
        "bis 15.12.",
        "im März",
        "Fahrradkeller",
        "Anwesend",
        "Posted on",
    ] {
        assert!(!section.contains(gone), "{gone}: {section}");
    }
    let page = nov15_page(e);
    let left = page::withdrawn_section(&page).expect("the lines people changed are marked");
    assert_eq!(
        &page[left.body.clone()],
        "Beschluss: Räder ohne Schild kommen im März in die Werkstatt."
    );
    assert!(left.range.start > page::chat_section(&page).unwrap().range.end);
    assert!(
        !page.contains("bis 15.12.") && !page.contains("Anwesend"),
        "{page}"
    );
    let f = filing_of(e, NOV15);
    assert!(!f.ahead && !f.adopted && f.skipped.is_empty(), "{f:?}");
    assert_eq!(f.read.decisions, ["Der Keller wird gestrichen (weiß)"]);
    assert_eq!(f.read.tasks, ["Ben fragt den Hausmeister"]);
    // the thread of the withdrawn message says what stayed; the other's says nothing of it
    let shown = |i: usize| e.chat.shown(&format!("$re-{i}")).unwrap();
    assert!(
        shown(0).starts_with("↩️ Withdrawn")
            && shown(0).contains("The lines people changed or added on the wiki page are kept"),
        "{}",
        shown(0)
    );
    assert!(
        !shown(1).contains("Withdrawn") && !shown(1).contains("kept"),
        "{}",
        shown(1)
    );
    // nothing more is written while nothing changes, and an edit of the message that is
    // left still lands
    let before = nov15_page(e);
    for min in 1..40 {
        let report = e.tick(at(2026, 11, 16, 11, min)).await;
        assert!(report.failed.is_empty(), "{:?}", report.failed);
    }
    assert_eq!(nov15_page(e), before);
    let at3 = at(2026, 11, 16, 12, 0);
    let again = edited2.replace("(weiß)", "(hellgrau)");
    e.edited(&room(), "$m2", &ben, "Ben", &again, at3, at3)
        .await;
    assert!(nov15_body(e).contains("gestrichen (hellgrau)"));
    assert!(nov15_page(e).contains("im März"));
}

#[tokio::test]
async fn one_of_several_messages_withdrawn_takes_its_untouched_part_away_whole() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    let part2 = "Protokoll Teil 2\nAufgabe: Ben fragt den Hausmeister\nBeschluss: Der Keller wird gestrichen";
    e.message(&room(), msg("$m2", "Ben", part2, now), now).await;
    // a person adds a line in the second message's part and changes none of the first's
    edit_copy(e, |t| t.push_str("\n\nCara: die Farbe ist im Keller."));
    // the second (last) message is withdrawn
    e.redacted(&room(), "$m2", at(2026, 11, 16, 11, 0)).await;
    let section = nov15_body(e);
    assert!(
        section.contains("Beschluss: Räder ohne Schild"),
        "{section}"
    );
    for gone in [
        "Teil 2",
        "Hausmeister",
        "gestrichen",
        "Cara: die Farbe",
        "Posted on",
    ] {
        assert!(!section.contains(gone), "{gone}: {section}");
    }
    // the line the person added in that part is kept, marked
    let page = nov15_page(e);
    let left = page::withdrawn_section(&page).expect("marked");
    assert_eq!(&page[left.body], "Cara: die Farbe ist im Keller.");
    assert!(!page.contains("Hausmeister"), "{page}");
    let f = filing_of(e, NOV15);
    assert!(!f.ahead && !f.adopted, "{f:?}");
    assert_eq!(
        f.read.decisions,
        ["Räder ohne Schild kommen im Januar in die Werkstatt."]
    );

    // nobody touched anything: the part goes without a trace
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    e.message(&room(), msg("$m2", "Ben", part2, now), now).await;
    e.redacted(&room(), "$m1", at(2026, 11, 16, 11, 0)).await;
    let page = nov15_page(e);
    assert!(page::withdrawn_section(&page).is_none(), "{page}");
    assert!(!page.contains(minutes::WITHDRAWN_LINE), "{page}");
    let section = nov15_body(e);
    assert_eq!(
        section,
        "Protokoll Teil 2\n\nAufgabe: Ben fragt den Hausmeister\n\nBeschluss: Der Keller wird gestrichen"
    );
    assert!(!e.chat.shown("$re-0").unwrap().contains("kept"));
}

#[tokio::test]
async fn a_meeting_closed_without_its_page_still_lists_its_chat_minutes() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 15, 22, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    {
        let mut docs = e.wiki.docs.lock().unwrap();
        let (_, del) = (docs.iter_mut())
            .find(|(d, _)| d.title == "House plenum 2026-11-15")
            .unwrap();
        *del = true;
    }
    for minute in 0..3 {
        e.tick(at(2026, 11, 15, 23, minute)).await;
    }
    assert!(closed(e, NOV15));
    let d = e.wiki.by_title("House plenum: Decisions").unwrap().text;
    assert!(d.contains("* Räder ohne Schild"), "{d}");
    let st = e.state.lock().await;
    assert!(open_tasks(&st)
        .iter()
        .any(|t| t.starts_with("Anna besorgt")));
}

#[tokio::test]
async fn an_edit_within_the_hour_starts_it_again_and_reaches_the_box() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 15, 22, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    let edited = SAMPLE.replace("im Januar", "im Februar");
    let at1 = at(2026, 11, 15, 22, 30);
    e.edited(
        &room(),
        "$m1",
        &person("Anna").id,
        "Anna",
        &edited,
        at1,
        at1,
    )
    .await;
    e.tick(at(2026, 11, 15, 23, 0)).await;
    e.tick(at(2026, 11, 15, 23, 1)).await;
    assert!(!closed(e, NOV15), "half an hour since the edit");
    e.tick(at(2026, 11, 15, 23, 30)).await;
    e.tick(at(2026, 11, 15, 23, 31)).await;
    assert!(closed(e, NOV15));
    let page = e.wiki.by_title("House plenum 2026-11-15").unwrap().text;
    assert!(
        page.contains("✅ Decided: Räder ohne Schild kommen im Februar"),
        "{page}"
    );
    assert!(!page.contains("im Januar"), "{page}");
}

#[tokio::test]
async fn undo_within_the_hour_keeps_the_meeting_open_with_its_topics() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    top(e, "Werkzeugregal", at(2026, 11, 13, 10, 0)).await;
    top(e, "Garten", at(2026, 11, 13, 10, 0)).await;
    let now = at(2026, 11, 15, 22, 0);
    let m1 = msg("$m1", "Anna", SAMPLE, now);
    e.message(&room(), m1.clone(), now).await;
    e.tick(at(2026, 11, 15, 22, 1)).await;
    e.tick(at(2026, 11, 15, 22, 2)).await;
    let a = take_reply(
        e,
        &person("Anna"),
        "!minutes undo",
        m1,
        at(2026, 11, 15, 22, 20),
    )
    .await;
    assert!(a.starts_with("↩️"), "{a}");
    for (d, h, m) in [(15, 22, 21), (15, 23, 30), (16, 9, 0), (16, 9, 1)] {
        e.tick(at(2026, 11, d, h, m)).await;
    }
    assert!(
        !closed(e, NOV15),
        "waits for minutes, as an empty page does"
    );
    // the wait is over: closed as a meeting without minutes, every topic moves on
    e.tick(at(2026, 11, 22, 21, 0)).await;
    e.tick(at(2026, 11, 22, 21, 1)).await;
    assert!(closed(e, NOV15));
    let st = e.state.lock().await;
    let headings: Vec<&str> = (st.plenums["house"].open_topics.iter())
        .map(|t| t.heading.as_str())
        .collect();
    assert_eq!(headings, ["### Werkzeugregal", "### Garten"]);
}

#[tokio::test]
async fn minutes_done_closes_at_once() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 15, 22, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    let cmd = crate::commands::parse_for("!minutes done", &[]).unwrap();
    let a = e
        .command(&room(), &person("Anna"), cmd, at(2026, 11, 15, 22, 5))
        .await;
    assert!(a.starts_with("👍"), "{a}");
    e.tick(at(2026, 11, 15, 22, 6)).await;
    e.tick(at(2026, 11, 15, 22, 7)).await;
    assert!(closed(e, NOV15));
}

#[tokio::test]
async fn the_room_failing_after_the_hour_closes_with_what_was_read() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    *e.chat.fail.lock().unwrap() = true;
    let now = at(2026, 11, 15, 22, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    assert_eq!(copies(e).len(), 1);
    e.tick(at(2026, 11, 15, 23, 0)).await;
    e.tick(at(2026, 11, 15, 23, 1)).await;
    assert!(closed(e, NOV15));
    let page = e.wiki.by_title("House plenum 2026-11-15").unwrap().text;
    assert!(page.contains("✅ Decided: Räder ohne Schild"), "{page}");
}

#[tokio::test]
async fn who_was_there_and_who_wrote_is_on_no_page() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let text = "Protokoll Hausplenum 15.11.\nAnwesend:\n- Anna\n- Ben\nEntschuldigt: Cara\nModeration: Anna\nProtokollantin: Ben\n\nFahrradkeller: zu voll.\nBeschluss: Räder ohne Schild kommen im Januar in die Werkstatt.\nAufgabe: Anna besorgt Schilder bis 30.11.";
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", text, now), now).await;
    assert_eq!(
        nov15_body(e),
        "Fahrradkeller: zu voll.\n\nBeschluss: Räder ohne Schild kommen im Januar in die Werkstatt.\n\nAufgabe: Anna besorgt Schilder bis 30.11."
    );
    let page = nov15_page(e);
    for gone in [
        "Anwesend",
        "Entschuldigt",
        "Moderation",
        "Protokollantin",
        "- Ben",
        "* Ben",
    ] {
        assert!(!page.contains(gone), "{gone}: {page}");
    }
    // what is read is what it was
    let f = filing_of(e, NOV15);
    assert_eq!(
        f.read.decisions,
        ["Räder ohne Schild kommen im Januar in die Werkstatt."]
    );
    assert_eq!(f.read.tasks, ["Anna besorgt Schilder bis 30.11."]);
    assert!(f.skipped.is_empty() && !f.ahead, "{f:?}");
    // an edit of those lines alone leaves the minutes on the page as they are (the notice
    // says the message was edited), and one of another line still lands
    let anna = person("Anna").id;
    let before = nov15_body(e);
    let at1 = at(2026, 11, 16, 10, 5);
    let who = text.replace("- Ben\n", "- Ben\n- Dan\n");
    e.edited(&room(), "$m1", &anna, "Anna", &who, at1, at1)
        .await;
    assert_eq!(nov15_body(e), before);
    assert!(!nov15_page(e).contains("Dan"));
    let at2 = at(2026, 11, 16, 10, 6);
    let other = who.replace("im Januar", "im Februar");
    e.edited(&room(), "$m1", &anna, "Anna", &other, at2, at2)
        .await;
    assert!(nov15_body(e).contains("im Februar"));
    assert!(!nov15_page(e).contains("Dan") && !nov15_page(e).contains("Anwesend"));
    // a line people wrote in the wiki is theirs, whatever it says
    edit_copy(e, |t| t.push_str("\n\nAnwesend: alle"));
    let at3 = at(2026, 11, 16, 10, 30);
    let third = other.replace("bis 30.11.", "bis 15.12.");
    e.edited(&room(), "$m1", &anna, "Anna", &third, at3, at3)
        .await;
    let body = nov15_body(e);
    assert!(
        body.contains("bis 15.12.") && body.contains("Anwesend: alle"),
        "{body}"
    );
}

#[tokio::test]
async fn a_block_for_the_decision_list_whose_answer_was_lost_is_not_appended_again() {
    // late chat minutes are edited; the block lands in the decision list, but the wiki's
    // answer is lost, and the next try is a minute later (another time in a new heading)
    let t = late_minutes_changed_in_the_wiki(|_, _| {}).await;
    let e = &t.engine;
    let anna = person("Anna").id;
    let other = SAMPLE.replace("im Januar", "im Februar");
    let at1 = at(2026, 11, 16, 14, 0);
    *e.wiki.lose_append.lock().unwrap() = true;
    e.edited(&room(), "$m1", &anna, "Anna", &other, at1, at1)
        .await;
    let list =
        |e: &Engine<FakeWiki, FakeChat>| e.wiki.by_title("House plenum: Decisions").unwrap().text;
    assert_eq!(
        list(e).matches("(updated").count(),
        1,
        "it landed: {}",
        list(e)
    );
    for min in 1..20 {
        e.tick(at(2026, 11, 16, 14, min)).await;
    }
    let d = list(e);
    assert_eq!(d.matches("(updated").count(), 1, "{d}");
    assert_eq!(d.matches("im Februar").count(), 1, "{d}");
    let f = filing_of(e, NOV15);
    assert!(f.listing.is_none() && !f.pending, "{f:?}");
    assert_eq!(
        f.listed.as_deref(),
        Some(&["Räder ohne Schild kommen im Februar in die Werkstatt.".to_owned()][..])
    );
    assert_eq!(decisions_of(e).len(), 1, "{:?}", decisions_of(e));
    // the next change is a block of its own
    let third = SAMPLE.replace("im Januar", "im März");
    let at2 = at(2026, 11, 16, 15, 0);
    e.edited(&room(), "$m1", &anna, "Anna", &third, at2, at2)
        .await;
    assert_eq!(list(e).matches("(updated").count(), 2, "{}", list(e));
}

#[tokio::test]
async fn late_minutes_and_their_edits_reach_the_lists_after_an_empty_close() {
    let mut t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    t.engine.minutes.wait_days = 0;
    let e = &t.engine;
    pages_made(e).await;
    e.tick(at(2026, 11, 16, 9, 0)).await;
    e.tick(at(2026, 11, 16, 9, 1)).await;
    assert!(closed(e, NOV15));
    let now = at(2026, 11, 16, 12, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    e.tick(at(2026, 11, 16, 12, 1)).await;
    let decisions =
        |e: &Engine<FakeWiki, FakeChat>| e.wiki.by_title("House plenum: Decisions").unwrap().text;
    let d = decisions(e);
    assert!(d.contains("### [House plenum 2026-11-15](https://wiki.test/doc/house-plenum-2026-11-15)\n\n* Räder ohne Schild"), "{d}");
    let page = e.wiki.by_title("House plenum 2026-11-15").unwrap();
    assert_eq!(copies(e).len(), 1);
    assert!(!page.text.contains("📥 Chat minutes:"), "{}", page.text);
    {
        let st = e.state.lock().await;
        let ps = &st.plenums["house"];
        assert!(ps
            .open_tasks
            .iter()
            .any(|t| t.text == "Anna besorgt Schilder bis 30.11."));
        assert!(ps
            .decisions
            .iter()
            .any(|d| d.text.starts_with("Räder ohne Schild")));
        assert_eq!(
            ps.open_topics.len(),
            1,
            "Werkzeugregal waits for the next page"
        );
    }
    let anna = person("Anna").id;
    // an edit that keeps the decisions: nothing in the list
    let same = SAMPLE.replace("Anwesend: Anna, Ben, Cara", "Anwesend: Anna, Ben");
    let at1 = at(2026, 11, 16, 13, 0);
    e.edited(&room(), "$m1", &anna, "Anna", &same, at1, at1)
        .await;
    assert_eq!(decisions(e), d);
    // one that changes them: one "(updated …)" block
    let other = same.replace("im Januar", "im Februar");
    let at2 = at(2026, 11, 16, 14, 0);
    e.edited(&room(), "$m1", &anna, "Anna", &other, at2, at2)
        .await;
    e.tick(at(2026, 11, 16, 14, 1)).await;
    let d2 = decisions(e);
    assert_eq!(
        d2.matches("(updated 16 Nov 2026, 14:00)").count(),
        1,
        "{d2}"
    );
    assert!(d2.contains("* Räder ohne Schild kommen im Februar"));
    assert!(copies(e)[0].text.contains("im Februar"));
    {
        let st = e.state.lock().await;
        let ps = &st.plenums["house"];
        let shown: Vec<&str> = ps.decisions.iter().map(|d| d.text.as_str()).collect();
        assert_eq!(
            shown,
            ["Räder ohne Schild kommen im Februar in die Werkstatt."]
        );
        assert_eq!(ps.open_topics.len(), 1);
    }
    // a task closed meanwhile (on a later page) does not come back when the minutes are
    // filed again (a retry, a rename)
    {
        let mut st = e.state.lock().await;
        st.plenums.get_mut("house").unwrap().open_tasks.clear();
        let f = st
            .minutes
            .plenums
            .get_mut("house")
            .unwrap()
            .filings
            .get_mut(NOV15)
            .unwrap();
        f.pending = true;
    }
    e.tick(at(2026, 11, 16, 14, 30)).await;
    assert!(e.state.lock().await.plenums["house"].open_tasks.is_empty());
    // withdrawn: the decisions and tasks leave again, the list says so
    e.redacted(&room(), "$m1", at(2026, 11, 16, 15, 0)).await;
    let st = e.state.lock().await;
    let ps = &st.plenums["house"];
    assert!(ps.decisions.is_empty() && ps.open_tasks.is_empty());
    drop(st);
    assert!(decisions(e).contains("(withdrawn 16 Nov 2026, 15:00)"));
}

/// Open tasks from an earlier meeting, so every page made from now on has them.
async fn with_open_tasks(e: &Engine<FakeWiki, FakeChat>, texts: &[&str]) {
    let mut st = e.state.lock().await;
    st.plenums.get_mut("house").unwrap().open_tasks = (texts.iter())
        .map(|t| Carried {
            text: (*t).into(),
            date: NaiveDate::from_ymd_opt(2026, 11, 1).unwrap(),
            link: String::new(),
        })
        .collect();
}

/// The meeting of 15 November waits for its minutes while the next page opens (the day
/// after its closing time), with the open tasks from before.
async fn next_page_open_while_nov15_waits(e: &Engine<FakeWiki, FakeChat>) {
    with_open_tasks(e, &["Ben: Tonne kaufen", "Cara: Liste"]).await;
    pages_made(e).await;
    e.tick(at(2026, 11, 17, 0, 5)).await;
    assert!(!closed(e, NOV15));
    let next = e.wiki.by_title("House plenum 2026-12-01").unwrap();
    assert!(
        next.text.contains("- [ ] Ben: Tonne kaufen"),
        "{}",
        next.text
    );
}

/// A meeting closed by a decision on its page, at the usual time.
async fn close_with_a_decision(e: &Engine<FakeWiki, FakeChat>, title: &str, day: u32) {
    edit_page(e, title, |t| t.push_str("\nDecision: Weiter so.\n"));
    e.tick(at(2026, 12, day, 9, 0)).await;
    e.tick(at(2026, 12, day, 9, 1)).await;
}

#[tokio::test]
async fn a_save_that_stops_after_the_state_keeps_the_lists_ahead_of_the_minutes() {
    let mut p = plenum("house", "House plenum", "!house:example.org");
    p.page_after_days = Some(1);
    let mut t = setup(vec![p]);
    t.engine.minutes.wait_days = 0;
    pages_made(&t.engine).await;
    t.engine.tick(at(2026, 11, 16, 9, 0)).await;
    t.engine.tick(at(2026, 11, 16, 9, 1)).await;
    t.engine.tick(at(2026, 11, 17, 0, 5)).await; // the next page opens
    let now = at(2026, 11, 17, 12, 0);
    (t.engine)
        .message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    // the new task goes onto the next page, and the save after it stops at its second
    // file
    let settings = crate::state::settings_path(&t.dir.path().join("state.json"));
    *t.engine.wiki.block_after_append.lock().unwrap() = Some(settings.clone());
    let more = format!("{SAMPLE}\nAufgabe: Ben fragt den Vermieter");
    let at1 = at(2026, 11, 17, 13, 0);
    let anna = person("Anna").id;
    (t.engine)
        .edited(&room(), "$m1", &anna, "Anna", &more, at1, at1)
        .await;
    std::fs::remove_dir(&settings).unwrap();
    restart(&mut t).await;
    t.engine.tick(at(2026, 11, 17, 13, 1)).await;
    let open = open_tasks(&*t.engine.state.lock().await);
    assert_eq!(
        open.iter()
            .filter(|t| *t == "Ben fragt den Vermieter")
            .count(),
        1,
        "{open:?}"
    );
    let next = t
        .engine
        .wiki
        .by_title("House plenum 2026-12-01")
        .unwrap()
        .text;
    assert_eq!(next.matches("Ben fragt den Vermieter").count(), 1, "{next}");
}

#[tokio::test]
async fn a_done_line_closes_a_task_for_the_pages_open_then_and_no_later_one() {
    let mut p = plenum("house", "House plenum", "!house:example.org");
    p.page_after_days = Some(1);
    let t = setup(vec![p]);
    let e = &t.engine;
    next_page_open_while_nov15_waits(e).await;
    let now = at(2026, 11, 17, 12, 0);
    let body = "Protokoll 15.11.\nAnwesend: alle\n- [x] Ben: Tonne kaufen\nNichts weiter.";
    e.message(&room(), msg("$m1", "Anna", body, now), now).await;
    for minute in 0..3 {
        e.tick(at(2026, 11, 17, 14, minute)).await;
    }
    assert!(closed(e, NOV15));
    {
        let st = e.state.lock().await;
        let open = open_tasks(&st);
        assert_eq!(open.len(), 1, "{open:?}");
        assert!(open[0].starts_with("Cara: Liste"), "{open:?}");
    }
    // the next page, open already, still has it unticked: it stays closed
    close_with_a_decision(e, "House plenum 2026-12-01", 2).await;
    assert!(closed(e, "house#2026-12-01"));
    let open = open_tasks(&*e.state.lock().await);
    assert!(!open.iter().any(|t| t.contains("Tonne")), "{open:?}");
    assert!(open.iter().any(|t| t.contains("Cara: Liste")), "{open:?}");
    // the same words as a new task on a page made later: a task of its own
    e.tick(at(2026, 12, 3, 0, 5)).await;
    edit_page(e, "House plenum 2026-12-15", |t| {
        t.push_str("\n- [ ] Ben: Tonne kaufen\n")
    });
    close_with_a_decision(e, "House plenum 2026-12-15", 16).await;
    assert!(closed(e, "house#2026-12-15"));
    let open = open_tasks(&*e.state.lock().await);
    assert!(open.iter().any(|t| t == "Ben: Tonne kaufen"), "{open:?}");
}

#[tokio::test]
async fn a_task_ticked_on_the_waiting_page_is_not_opened_again_by_the_next_one() {
    let mut p = plenum("house", "House plenum", "!house:example.org");
    p.page_after_days = Some(1);
    let t = setup(vec![p]);
    let e = &t.engine;
    next_page_open_while_nov15_waits(e).await;
    edit_page(e, "House plenum 2026-11-15", |t| {
        *t = t.replacen("- [ ] Ben: Tonne kaufen", "- [x] Ben: Tonne kaufen", 1);
    });
    let now = at(2026, 11, 17, 12, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    for minute in 0..3 {
        e.tick(at(2026, 11, 17, 14, minute)).await;
    }
    assert!(closed(e, NOV15));
    close_with_a_decision(e, "House plenum 2026-12-01", 2).await;
    assert!(closed(e, "house#2026-12-01"));
    let open = open_tasks(&*e.state.lock().await);
    assert!(!open.iter().any(|t| t.contains("Tonne")), "{open:?}");
    assert!(open.iter().any(|t| t.contains("Cara: Liste")), "{open:?}");
}

#[tokio::test]
async fn a_task_ticked_on_the_open_next_page_is_not_added_again() {
    let mut p = plenum("house", "House plenum", "!house:example.org");
    p.page_after_days = Some(1);
    let t = setup(vec![p]);
    let e = &t.engine;
    next_page_open_while_nov15_waits(e).await;
    edit_page(e, "House plenum 2026-12-01", |t| {
        *t = t.replacen("- [ ] Ben: Tonne kaufen", "- [x] Ben: Tonne kaufen", 1);
    });
    let now = at(2026, 11, 17, 12, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    for minute in 0..3 {
        e.tick(at(2026, 11, 17, 14, minute)).await;
    }
    assert!(closed(e, NOV15));
    let next = e.wiki.by_title("House plenum 2026-12-01").unwrap().text;
    assert_eq!(next.matches("Ben: Tonne kaufen").count(), 1, "{next}");
    assert!(next.contains("- [ ] Anna besorgt Schilder"), "{next}");
}

#[tokio::test]
async fn an_archived_next_page_is_skipped_like_a_deleted_one() {
    let mut p = plenum("house", "House plenum", "!house:example.org");
    p.page_after_days = Some(1);
    let t = setup(vec![p]);
    let e = &t.engine;
    pages_made(e).await;
    top(e, "Werkzeugregal", at(2026, 11, 13, 10, 0)).await;
    next_page_open_while_nov15_waits(e).await;
    {
        let mut docs = e.wiki.docs.lock().unwrap();
        let (d, _) = (docs.iter_mut())
            .find(|(d, _)| d.title == "House plenum 2026-12-01")
            .unwrap();
        d.archived = true;
    }
    let now = at(2026, 11, 17, 12, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    for minute in 0..3 {
        e.tick(at(2026, 11, 17, 14, minute)).await;
    }
    assert!(closed(e, NOV15));
    let report = e.tick(at(2026, 11, 17, 14, 3)).await;
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert!(report.unavailable.is_empty(), "{:?}", report.unavailable);
    assert_eq!(
        e.state.lock().await.plenums["house"].open_topics.len(),
        1,
        "Werkzeugregal waits for a page it can go onto"
    );
}

fn open_tasks(st: &State) -> Vec<String> {
    (st.plenums["house"].open_tasks.iter())
        .map(|t| t.text.clone())
        .collect()
}

#[tokio::test]
async fn tasks_of_late_minutes_go_onto_the_open_next_page_and_outlive_its_close() {
    let mut p = plenum("house", "House plenum", "!house:example.org");
    p.page_after_days = Some(1);
    let mut t = setup(vec![p]);
    t.engine.minutes.wait_days = 0;
    let e = &t.engine;
    pages_made(e).await;
    e.tick(at(2026, 11, 16, 9, 0)).await;
    e.tick(at(2026, 11, 16, 9, 1)).await;
    assert!(closed(e, NOV15));
    // the next page opens the day after, before any minutes came
    e.tick(at(2026, 11, 17, 0, 5)).await;
    let next = || e.wiki.by_title("House plenum 2026-12-01").unwrap().text;
    assert!(!next().contains("Anna besorgt Schilder"));
    let now = at(2026, 11, 17, 12, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    let line = "- [ ] Anna besorgt Schilder bis 30.11. (since 15 Nov 2026)";
    assert_eq!(next().matches(line).count(), 1, "{}", next());
    // filed again (an edit that keeps the task): not a second time
    let edited = SAMPLE.replace("Anna, Ben, Cara", "Anna, Ben");
    let anna = person("Anna").id;
    let at1 = at(2026, 11, 17, 13, 0);
    e.edited(&room(), "$m1", &anna, "Anna", &edited, at1, at1)
        .await;
    assert_eq!(next().matches(line).count(), 1, "{}", next());
    // an edit that adds a task: that one too
    let more = format!("{edited}\nAufgabe: Ben fragt den Vermieter");
    let at2 = at(2026, 11, 17, 14, 0);
    e.edited(&room(), "$m1", &anna, "Anna", &more, at2, at2)
        .await;
    assert!(next().contains("- [ ] Ben fragt den Vermieter (since 15 Nov 2026)"));
    // the next meeting closes with its page as it is: both are still open
    for minute in 0..3 {
        e.tick(at(2026, 12, 2, 10, minute)).await;
    }
    assert!(closed(e, "house#2026-12-01"));
    let open = open_tasks(&*e.state.lock().await);
    assert!(open.iter().any(|t| t.contains("Anna besorgt Schilder")));
    assert!(open.iter().any(|t| t.contains("Ben fragt den Vermieter")));
    assert_eq!(open.len(), 2, "{open:?}");
}

#[tokio::test]
async fn tasks_of_minutes_filed_by_a_later_day_stay_when_an_earlier_meeting_closes() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    // the meeting of the 15th waits for its minutes; a spontaneous meeting on the 17th
    let body = "Minutes 17.11.\nPresent: Anna, Ben\nIn the yard.\nTask: Ben mends the gate";
    let now = at(2026, 11, 17, 20, 0);
    e.message(&room(), msg("$m1", "Anna", body, now), now).await;
    let st = e.state.lock().await;
    assert!(st.minutes.plenums["house"]
        .filings
        .contains_key("day:2026-11-17"));
    assert_eq!(open_tasks(&st), ["Ben mends the gate"]);
    drop(st);
    // the wait is over: the earlier meeting closes empty and keeps the later task
    e.tick(at(2026, 11, 23, 9, 0)).await;
    e.tick(at(2026, 11, 23, 9, 1)).await;
    assert!(closed(e, NOV15));
    assert_eq!(open_tasks(&*e.state.lock().await), ["Ben mends the gate"]);
}

#[tokio::test]
async fn a_name_as_a_done_line_closes_no_task() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    {
        let mut st = e.state.lock().await;
        let ps = st.plenums.get_mut("house").unwrap();
        for text in ["Anna: order the name tags", "Anna: call the landlord"] {
            ps.open_tasks.push(Carried {
                text: text.into(),
                date: chrono::NaiveDate::from_ymd_opt(2026, 11, 1).unwrap(),
                link: String::new(),
            });
        }
    }
    let body = "Minutes 13.11.\nPresent: Anna\nIn the yard.\nNothing else.\nDone: Anna";
    let now = at(2026, 11, 13, 20, 0);
    e.message(&room(), msg("$m1", "Ben", body, now), now).await;
    assert_eq!(open_tasks(&*e.state.lock().await).len(), 2);
    // the task's own words close it, and only it
    let named = body.replace("Done: Anna", "Done: Anna: call the landlord");
    let ben = person("Ben").id;
    let at1 = at(2026, 11, 13, 21, 0);
    e.edited(&room(), "$m1", &ben, "Ben", &named, at1, at1)
        .await;
    assert_eq!(
        open_tasks(&*e.state.lock().await),
        ["Anna: order the name tags"]
    );
}

#[tokio::test]
async fn a_confidential_meetings_reply_has_no_wiki_link() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let cmd = crate::commands::parse_for("!minutes confidential 15.11.", &[]).unwrap();
    let a = e
        .command(&room(), &person("Anna"), cmd, at(2026, 11, 13, 10, 0))
        .await;
    assert!(a.starts_with("🔒"), "{a}");
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    let r = replies(e);
    assert!(
        r[0].starts_with("📥 Filed as the minutes of House plenum") && !r[0].contains("https://"),
        "{}",
        r[0]
    );
    assert_eq!(copies(e).len(), 1, "the wiki has it as always");
}

#[tokio::test]
async fn the_section_follows_its_meeting_when_it_moves() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 15, 19, 30);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    // moved (still to come in the calendar's eyes: a day later)
    {
        let mut st = e.state.lock().await;
        let ps = st.plenums.get_mut("house").unwrap();
        for o in ps.occurrences.iter_mut().filter(|o| o.id == NOV15) {
            o.start = "2026-11-16 19:00".parse().unwrap();
            o.end = Some(o.start.0 + Duration::hours(2));
        }
    }
    e.tick(at(2026, 11, 15, 19, 31)).await;
    e.tick(at(2026, 11, 15, 19, 32)).await;
    let c = copies(e);
    assert_eq!(
        c[0].title, "House plenum 2026-11-16",
        "the page moved with it: {c:?}"
    );
}

fn ben_is_known(e: &Engine<FakeWiki, FakeChat>) {
    use mxbot_common::directory::{People, Person};
    let house: OwnedUserId = "@ben:example.org".try_into().unwrap();
    e.set_people(&People::new(vec![Person {
        id: "u-ben".into(),
        username: "ben".into(),
        name: "Ben Berg".into(),
        email: None,
        active: true,
        groups: Default::default(),
        stay_until: None,
        matrix: mxbot_common::directory::Matrix {
            house,
            linked: Vec::new(),
            preferred: None,
        },
    }]));
}

const ROOM: &str = "!house:example.org";

#[tokio::test]
async fn wiki_minutes_in_full_are_one_message_and_pinned() {
    let t = setup(vec![plenum("house", "House plenum", ROOM)]);
    let e = &t.engine;
    ben_is_known(e);
    // a pin of someone else's stays
    e.chat
        .room_pins
        .lock()
        .unwrap()
        .push((ROOM.into(), "$someones".into()));
    pages_made(e).await;
    top(e, "Bins", at(2026, 11, 13, 10, 0)).await;
    top(e, "Garden", at(2026, 11, 13, 10, 0)).await;
    edit_page(e, "House plenum 2026-11-15", |t| {
        *t = t.replacen("\n**Outcome**", "\n**Outcome**\n\nyellow ones\n\nDecision: We buy yellow bins.\n\n- [ ] @[Ben Berg](mention://m1/user/u1): order them", 1);
    });
    e.tick(at(2026, 11, 16, 9, 0)).await;
    e.tick(at(2026, 11, 16, 9, 1)).await;
    assert!(closed(e, NOV15));
    let texts = e.chat.texts();
    let last = texts.last().unwrap();
    assert!(
        last.starts_with(
            "📋 **Minutes of House plenum**, Sunday, 15 November 2026 at 19:00\n\n**Bins**"
        ),
        "{last}"
    );
    assert!(last.contains("**Bins**\n- yellow ones\n- Decision: We buy yellow bins.\n- ☐ [Ben Berg](https://matrix.to/#/@ben:example.org): order them"), "{last}");
    assert!(
        last.contains("**Garden** (on the next page)") && last.contains("**Postponed:** Garden")
    );
    assert!(last.contains("**Open tasks**"));
    assert!(last.ends_with("The page: https://wiki.test/doc/house-plenum-2026-11-15"));
    // the page says when it went into the room, in local time, and links the message, once
    let page = e.wiki.by_title("House plenum 2026-11-15").unwrap().text;
    assert_eq!(page.matches("📤 Posted in Matrix").count(), 1, "{page}");
    assert!(
        page.contains(":::info\n📤 Posted in Matrix on 16 November 2026 at 09:01 · [View in Matrix](https://matrix.to/#/!house:example.org/$ev-1)\n:::"),
        "{page}"
    );
    // (no section of chat minutes: nothing the bot would write into)
    assert!(page::chat_section(&page).is_none());
    assert!(page.find("📤").unwrap() < page.find("## Topics").unwrap());
    e.tick(at(2026, 11, 16, 9, 2)).await;
    let again = e.wiki.by_title("House plenum 2026-11-15").unwrap().text;
    assert_eq!(again.matches("📤").count(), 1);
    assert_eq!(
        e.chat.pinged.lock().unwrap().len(),
        1,
        "the mentions the summary had"
    );
    assert_eq!(
        e.chat
            .kinds()
            .iter()
            .filter(|k| **k == Notice::Summary)
            .count(),
        1
    );
    let first = format!("$ev-{}", texts.len() - 1);
    assert_eq!(
        e.chat.pinned_in(ROOM),
        ["$someones".to_owned(), first.clone()]
    );

    // the next meeting's minutes take the pin; the person's stays
    e.tick(at(2026, 11, 28, 19, 0)).await;
    edit_page(e, "House plenum 2026-12-01", |t| {
        t.push_str("\nDecision: More bins.\n")
    });
    e.tick(at(2026, 12, 2, 9, 0)).await;
    e.tick(at(2026, 12, 2, 9, 1)).await;
    let second = format!("$ev-{}", e.chat.texts().len() - 1);
    assert_ne!(first, second);
    assert_eq!(e.chat.pinned_in(ROOM), ["$someones".to_owned(), second]);
}

/// Minutes written on the page, shared in full, too long for one message: the room gets the
/// summary (the decisions and the open tasks) with the link to the page, and nothing else.
#[tokio::test]
async fn minutes_too_long_for_one_message_give_the_summary_with_the_link() {
    let t = setup(vec![plenum("house", "House plenum", ROOM)]);
    let e = &t.engine;
    pages_made(e).await;
    top(e, "Bins", at(2026, 11, 13, 10, 0)).await;
    let notes: String = (0..600)
        .map(|i| format!("- note {i}: what was said about the bins, at some length\n"))
        .collect();
    assert!(notes.chars().count() > protocol::MINUTES_MESSAGE_MAX);
    edit_page(e, "House plenum 2026-11-15", |t| {
        *t = t.replacen(
            "\n**Outcome**",
            &format!("\n**Outcome**\n\nyellow ones\n\n{notes}\nDecision: We buy yellow bins.\n\n- [ ] Ben: order them"),
            1,
        );
    });
    let before = e.chat.texts().len();
    e.tick(at(2026, 11, 16, 9, 0)).await; // the result box
    e.tick(at(2026, 11, 16, 9, 1)).await; // closed
    assert!(closed(e, NOV15));
    let texts = e.chat.texts();
    assert_eq!(
        texts.len(),
        before + 1,
        "one message: {:?}",
        &texts[before..]
    );
    let last = texts.last().unwrap();
    let link = "https://wiki.test/doc/house-plenum-2026-11-15";
    assert!(
        last.starts_with(&format!(
            "✅ The minutes of **House plenum** on Sunday, 15 November 2026 at 19:00 are closed: {link}"
        )),
        "{last}"
    );
    assert!(
        last.contains("**Decisions**\n\n- We buy yellow bins."),
        "{last}"
    );
    assert!(
        last.contains("**Open tasks**\n\n- Ben: order them"),
        "{last}"
    );
    assert!(!last.contains("note 1:") && !last.contains("PDF"), "{last}");
    assert!(last.chars().count() < protocol::MINUTES_MESSAGE_MAX);
    assert_eq!(
        (e.chat.kinds().iter())
            .filter(|k| **k == Notice::Summary)
            .count(),
        1
    );
    assert!(e.chat.pinned_in(ROOM).is_empty(), "a summary is not pinned");
    // the page says that the summary went into the room, and has no line about a file
    let page = nov15_page(e);
    assert_eq!(
        page.matches("📤 Summary posted in Matrix").count(),
        1,
        "{page}"
    );
    assert!(!page.contains(page::PDF_LINE) && !page.contains("attachments"));
}

#[tokio::test]
async fn too_long_a_message_and_the_other_modes_send_what_they_sent_before() {
    // too long: the summary
    let t = setup(vec![plenum("house", "House plenum", ROOM)]);
    let e = &t.engine;
    pages_made(e).await;
    edit_page(e, "House plenum 2026-11-15", |t| {
        for i in 0..1500 {
            t.push_str(&format!("\nDecision: number {i} of many.\n"));
        }
    });
    e.tick(at(2026, 11, 16, 9, 0)).await;
    e.tick(at(2026, 11, 16, 9, 1)).await;
    let last = e.chat.texts().last().unwrap().clone();
    assert!(
        last.starts_with("✅ The minutes of **House plenum**") && last.contains("**Decisions**"),
        "{}",
        &last[..80]
    );
    assert!(e.chat.pinned_in(ROOM).is_empty(), "a summary is not pinned");

    for (mode, quiet) in [
        (Publication::Link, false),
        (Publication::Confidential, false),
        (Publication::Full, true),
    ] {
        let mut p = plenum("house", "House plenum", ROOM);
        p.publication = mode;
        if quiet {
            p.messages = Messages::Quiet;
        }
        let t = setup(vec![p]);
        let e = &t.engine;
        pages_made(e).await;
        edit_page(e, "House plenum 2026-11-15", |t| {
            t.push_str("\nDecision: Kompost kommt.\n")
        });
        e.tick(at(2026, 11, 16, 9, 0)).await;
        e.tick(at(2026, 11, 16, 9, 1)).await;
        assert!(closed(e, NOV15));
        let texts = e.chat.texts();
        if quiet {
            assert_eq!(texts.len(), 1, "the link message only: {texts:?}");
        } else {
            assert!(
                texts.last().unwrap().contains("are closed"),
                "{mode:?}: {texts:?}"
            );
            assert!(!texts.last().unwrap().contains("Kompost"));
        }
        assert!(e.chat.pinned_in(ROOM).is_empty());
    }
}

#[tokio::test]
async fn chat_minutes_are_pinned_and_unpinned_when_withdrawn() {
    let t = setup(vec![plenum("house", "House plenum", ROOM)]);
    let e = &t.engine;
    e.chat
        .room_pins
        .lock()
        .unwrap()
        .push((ROOM.into(), "$someones".into()));
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    e.tick(at(2026, 11, 16, 10, 1)).await;
    assert_eq!(e.chat.pinned_in(ROOM), ["$someones", "$m1"]);
    let calls = *e.chat.pin_events.lock().unwrap();
    e.tick(at(2026, 11, 16, 10, 2)).await;
    assert_eq!(
        *e.chat.pin_events.lock().unwrap(),
        calls,
        "only when it changes"
    );
    e.redacted(&room(), "$m1", at(2026, 11, 16, 11, 0)).await;
    e.tick(at(2026, 11, 16, 11, 1)).await;
    assert_eq!(e.chat.pinned_in(ROOM), ["$someones"]);
}

#[tokio::test]
async fn a_room_that_does_not_let_the_bot_pin_and_pin_off() {
    let t = setup(vec![plenum("house", "House plenum", ROOM)]);
    let e = &t.engine;
    *e.chat.no_room_pins.lock().unwrap() = true;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    for min in 1..4 {
        e.tick(at(2026, 11, 16, 10, min)).await;
    }
    assert_eq!(*e.chat.pin_events.lock().unwrap(), 1, "tried once");
    assert_eq!(copies(e).len(), 1, "and goes on");

    let mut t = setup(vec![plenum("house", "House plenum", ROOM)]);
    t.engine.minutes.pin = false;
    let e = &t.engine;
    pages_made(e).await;
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    e.tick(at(2026, 11, 16, 10, 1)).await;
    assert_eq!(*e.chat.pin_events.lock().unwrap(), 0);
}

async fn with_open_task(e: &Engine<FakeWiki, FakeChat>) {
    let mut st = e.state.lock().await;
    st.plenums.get_mut("house").unwrap().open_tasks = vec![Carried {
        text: "Ben: write to the landlord (since 1 Nov 2026)".into(),
        date: NaiveDate::from_ymd_opt(2026, 11, 1).unwrap(),
        link: String::new(),
    }];
}

fn templates(e: &Engine<FakeWiki, FakeChat>) -> Vec<(String, String)> {
    let kinds = e.chat.notices.lock().unwrap().clone();
    (e.chat.sent.lock().unwrap().iter())
        .enumerate()
        .filter(|(_, (_, _, txn))| {
            kinds
                .iter()
                .any(|(t, k)| t == txn && *k == Notice::Template)
        })
        .map(|(i, (_, text, _))| (format!("$ev-{i}"), text.clone()))
        .collect()
}

#[tokio::test]
async fn the_template_of_a_full_meeting_has_its_topics_and_open_tasks() {
    let t = setup(vec![plenum("house", "House plenum", ROOM)]);
    let e = &t.engine;
    with_open_task(e).await;
    pages_made(e).await;
    top(e, "Bins", at(2026, 11, 13, 10, 0)).await;
    top(e, "Garden_party", at(2026, 11, 13, 10, 0)).await;
    e.tick(at(2026, 11, 15, 18, 30)).await; // the reminder, then the template
    let kinds = e.chat.kinds();
    assert_eq!(
        &kinds[kinds.len() - 2..],
        [Notice::Reminder, Notice::Template]
    );
    let posted = templates(e);
    assert_eq!(posted.len(), 1);
    let text = &posted[0].1;
    assert_eq!(
        text,
        "# Minutes House plenum 15 November 2026\n\n## 1. Bins\n\n**Background**\n\n**Outcome**\n\n## 2. Garden\\_party\n\n**Background**\n\n**Outcome**\n\n## Next Plenum – Agenda\n-\n\n## Done\n- [ ] Ben: write to the landlord (since 1 Nov 2026)"
    );
    assert!(e.wiki.by_title("House plenum: Chat template").is_some());
    // once: not again at the next ticks, nor after a restart
    e.tick(at(2026, 11, 15, 18, 31)).await;
    e.tick(at(2026, 11, 15, 19, 0)).await;
    assert_eq!(templates(e).len(), 1);

    // posted back as it is: no minutes, nothing taken, nothing said
    let now = at(2026, 11, 15, 21, 30);
    e.message(&room(), msg("$m1", "Anna", text, now), now).await;
    assert!(!e
        .state
        .lock()
        .await
        .minutes
        .plenums
        .get("house")
        .is_some_and(|m| m.filings.contains_key(NOV15)));
    assert!(replies(e).is_empty() && reactions(e) == 0);
    let edits = e.chat.edits.lock().unwrap().clone();
    assert!(
        edits.iter().all(|x| x.1 != posted[0].0),
        "the template stays as it is"
    );
    // filled in: taken, the template message now one line
    let filled = text.replacen("**Outcome**\n", "**Outcome**\n✅ Yellow ones\n", 1);
    e.message(&room(), msg("$m2", "Anna", &filled, now), now)
        .await;
    {
        let st = e.state.lock().await;
        let f = &st.minutes.plenums["house"].filings[NOV15];
        assert_eq!(f.read.decisions, ["Bins: Yellow ones"], "{:?}", f.read);
        assert!(
            f.read.done.is_empty(),
            "an open task is not done: {:?}",
            f.read
        );
    }
    let edits = e.chat.edits.lock().unwrap().clone();
    let shortened: Vec<_> = edits.iter().filter(|x| x.1 == posted[0].0).collect();
    assert_eq!(shortened.len(), 1);
    assert_eq!(
        shortened[0].2,
        "📋 Template for House plenum on Sunday, 15 November 2026 at 19:00. The minutes are filed."
    );
    // the meeting closes with them (after a quiet hour); the template is not edited again
    e.tick(at(2026, 11, 15, 22, 30)).await;
    e.tick(at(2026, 11, 15, 22, 31)).await;
    assert!(closed(e, NOV15));
    assert_eq!(
        e.chat
            .edits
            .lock()
            .unwrap()
            .iter()
            .filter(|x| x.1 == posted[0].0)
            .count(),
        1
    );
}

#[tokio::test]
async fn the_template_names_a_mentioned_person_without_the_wikis_link() {
    let t = setup(vec![plenum("house", "House plenum", ROOM)]);
    let e = &t.engine;
    with_open_tasks(
        e,
        &["@[Ben Berg](mention://m1/user/u1): write to the landlord"],
    )
    .await;
    pages_made(e).await;
    e.tick(at(2026, 11, 15, 18, 30)).await;
    let text = templates(e)[0].1.clone();
    assert!(!text.contains("mention://"), "{text}");
    assert!(
        text.contains("- [ ] @Ben Berg: write to the landlord"),
        "{text}"
    );
}

#[tokio::test]
async fn a_filled_in_template_is_read_entry_by_entry() {
    let filled = "Minutes House plenum 15 November 2026\nPresent: Anna, Ben\nFacilitation: Anna\nMinutes by: Ben\n\n## Bins\nWe buy yellow ones.\n\nDecisions:\n- Yellow bins for the yard\n- A new rota\n\nTasks:\n- Ben: order the bins\n- [ ] Cara: write the rota\n\nPostponed:\n- Garden party\n\nDone:\n- [x] Ben: write to the landlord (since 1 Nov 2026)\n- [ ] Dirk: still open";
    let r = minutes::read(filled);
    assert_eq!(r.decisions, ["Yellow bins for the yard", "A new rota"]);
    assert_eq!(r.tasks, ["Ben: order the bins", "Cara: write the rota"]);
    assert_eq!(r.postponed, ["Garden party"]);
    assert_eq!(r.done, ["Ben: write to the landlord (since 1 Nov 2026)"]);
    assert!(minutes::is_minutes(filled));
}

#[tokio::test]
async fn a_link_or_confidential_meetings_template_has_no_wiki_content() {
    for mode in [Publication::Link, Publication::Confidential] {
        let mut p = plenum("house", "House plenum", ROOM);
        p.publication = mode;
        let t = setup(vec![p]);
        let e = &t.engine;
        with_open_task(e).await;
        pages_made(e).await;
        top(e, "Bins", at(2026, 11, 13, 10, 0)).await;
        e.tick(at(2026, 11, 15, 18, 30)).await;
        let text = templates(e)[0].1.clone();
        assert!(
            !text.contains("Bins") && !text.contains("landlord"),
            "{mode:?}: {text}"
        );
        // (one topic's block without a title, to write the topics into)
        assert_eq!(
            text,
            "# Minutes House plenum 15 November 2026\n\n## 1.\n\n**Background**\n\n**Outcome**\n\n## Next Plenum – Agenda\n-\n\n## Done",
            "{mode:?}"
        );
        // posted back as it is, it is no minutes
        let now = at(2026, 11, 15, 21, 30);
        e.message(&room(), msg("$m1", "Anna", &text, now), now)
            .await;
        assert!(replies(e).is_empty() && reactions(e) == 0, "{mode:?}");
    }
}

#[tokio::test]
async fn the_template_filled_in_the_way_the_house_writes_minutes_is_read() {
    let t = setup(vec![plenum("house", "House plenum", ROOM)]);
    let e = &t.engine;
    with_open_task(e).await;
    pages_made(e).await;
    top(e, "Bins", at(2026, 11, 13, 10, 0)).await;
    top(e, "Garden party", at(2026, 11, 13, 10, 0)).await;
    e.tick(at(2026, 11, 15, 18, 30)).await;
    let text = templates(e)[0].1.clone();
    // each topic: what it is about, then a line for each result after "Outcome"
    let filled = text
        .replacen(
            "**Background**\n\n**Outcome**\n",
            "**Background**\nThe yellow bin is full by Thursday.\n\n**Outcome**\n✅ Approved: We buy a second yellow bin.\n➡️ ToDo: Cara orders the bin\n",
            1,
        )
        .replacen(
            "**Background**\n\n**Outcome**\n",
            "**Background**\nWho organises it?\n\n**Discussion**\nNobody has time before spring.\n\n**Outcome**\n⏳ Deferred: The garden party waits until spring.\n",
            1,
        )
        .replace("## Next Plenum – Agenda\n-", "## Next Plenum – Agenda\n- Compost")
        .replace("- [ ] Ben: write to the landlord", "- [x] Ben: write to the landlord");
    assert!(
        filled.contains("Thursday") && filled.contains("until spring") && filled.contains("[x]")
    );
    let now = at(2026, 11, 15, 21, 30);
    e.message(&room(), msg("$m1", "Anna", &filled, now), now)
        .await;
    let f = filing_of(e, NOV15);
    assert_eq!(f.read.decisions, ["Bins: We buy a second yellow bin."]);
    assert_eq!(f.read.tasks, ["Cara orders the bin"]);
    // (what is deferred and what is named for the next plenum both come onto its page)
    assert_eq!(
        f.read.postponed,
        ["The garden party waits until spring.", "Compost"]
    );
    assert_eq!(f.read.done.len(), 1, "{:?}", f.read.done);
    assert!(f.read.done[0].starts_with("Ben: write to the landlord"));
    // the page has the minutes as written: headings, labels and lines, without the title
    let body = nov15_body(e);
    for want in [
        "## 1. Bins",
        "**Background**",
        "The yellow bin is full by Thursday.",
        "**Outcome**",
        "✅ Approved: We buy a second yellow bin.",
        "**Discussion**",
        "## Next Plenum – Agenda",
        "Compost",
    ] {
        assert!(body.contains(want), "{want}: {body}");
    }
    assert!(!body.contains("Minutes House plenum"), "{body}");
}

#[tokio::test]
async fn a_template_edited_in_the_wiki_is_used_and_its_minutes_read() {
    let t = setup(vec![plenum("house", "House plenum", ROOM)]);
    let e = &t.engine;
    pages_made(e).await;
    edit_page(e, "House plenum: Chat template", |t| {
        *t = "Unsere Vorlage:\n\n```\nProtokoll {{plenum}} {{date}}\nAnwesend:\n\nBeschlüsse:\n-\n\nAufgaben:\n-\n\nVertagt:\n-\n\nErledigt:\n{{open_tasks}}\n```\n".into();
    });
    e.tick(at(2026, 11, 15, 18, 30)).await;
    let text = templates(e)[0].1.clone();
    assert_eq!(text, "Protokoll House plenum 15 November 2026\nAnwesend:\n\nBeschlüsse:\n-\n\nAufgaben:\n-\n\nVertagt:\n-\n\nErledigt:");
    // the bot's text is not put back: someone changed it
    e.tick(at(2026, 11, 15, 20, 0)).await;
    let doc = e.wiki.by_title("House plenum: Chat template").unwrap();
    assert!(doc.text.starts_with("Unsere Vorlage"));
    let filled = text
        .replace("Beschlüsse:\n-", "Beschlüsse:\n- Gelbe Tonnen")
        .replace("Aufgaben:\n-", "Aufgaben:\n- Ben bestellt sie")
        .replace("Vertagt:\n-", "Vertagt:\n- Gartenfest");
    let now = at(2026, 11, 15, 21, 30);
    e.message(&room(), msg("$m1", "Anna", &filled, now), now)
        .await;
    let st = e.state.lock().await;
    let f = &st.minutes.plenums["house"].filings[NOV15];
    assert_eq!(f.read.decisions, ["Gelbe Tonnen"]);
    assert_eq!(f.read.tasks, ["Ben bestellt sie"]);
    assert_eq!(f.read.postponed, ["Gartenfest"]);
}

#[tokio::test]
async fn the_automatic_template_not_in_quiet_nor_switched_off_nor_twice() {
    let mut p = plenum("house", "House plenum", ROOM);
    p.messages = Messages::Quiet;
    let t = setup(vec![p]);
    pages_made(&t.engine).await;
    t.engine.tick(at(2026, 11, 15, 18, 30)).await;
    assert!(templates(&t.engine).is_empty(), "quiet");

    let mut t = setup(vec![plenum("house", "House plenum", ROOM)]);
    t.engine.minutes.template = false;
    pages_made(&t.engine).await;
    t.engine.tick(at(2026, 11, 15, 18, 30)).await;
    assert!(templates(&t.engine).is_empty(), "template = false");

    let mut t = setup(vec![plenum("house", "House plenum", ROOM)]);
    pages_made(&t.engine).await;
    t.engine.tick(at(2026, 11, 15, 18, 30)).await;
    restart(&mut t).await;
    t.engine.tick(at(2026, 11, 15, 18, 31)).await;
    assert_eq!(templates(&t.engine).len(), 1, "not after a restart");
}

#[tokio::test]
async fn the_template_is_shortened_at_a_close_without_minutes_and_the_commands_is_not() {
    let mut t = setup(vec![plenum("house", "House plenum", ROOM)]);
    t.engine.minutes.wait_days = 0;
    let e = &t.engine;
    pages_made(e).await;
    e.tick(at(2026, 11, 15, 18, 30)).await;
    let cmd = crate::commands::parse_for("!minutes template", &[]).unwrap();
    let a = e
        .answer(
            &room(),
            &person("Anna"),
            cmd,
            Origin::default(),
            at(2026, 11, 15, 20, 0),
            Scope::Room,
        )
        .await;
    assert!(a.is_empty(), "{a:?}");
    let posted = templates(e);
    assert_eq!(
        posted.len(),
        3,
        "the automatic one, the command's line and its template"
    );
    assert!(posted[1]
        .1
        .starts_with("📋 The template for House plenum on Sunday, 15 November 2026 at 19:00"));
    assert!(posted[2]
        .1
        .starts_with("# Minutes House plenum 15 November 2026"));
    e.tick(at(2026, 11, 16, 9, 0)).await;
    e.tick(at(2026, 11, 16, 9, 1)).await;
    assert!(closed(e, NOV15));
    let edits = e.chat.edits.lock().unwrap().clone();
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(edits[0].1, posted[0].0);
    assert!(edits[0]
        .2
        .ends_with("The meeting is closed. `!minutes template` gives it again."));
}

#[tokio::test]
async fn a_template_edit_that_failed_is_tried_again() {
    let t = setup(vec![plenum("house", "House plenum", ROOM)]);
    let e = &t.engine;
    pages_made(e).await;
    e.tick(at(2026, 11, 15, 18, 30)).await;
    assert_eq!(templates(e).len(), 1);
    // as after a try that the homeserver did not take: counted, the text still the template
    {
        let mut st = e.state.lock().await;
        let m = st.plenums.get_mut("house").unwrap();
        let sent = m.meetings.get_mut(NOV15).unwrap().template_message.as_mut();
        sent.unwrap().edits = 1;
    }
    let now = at(2026, 11, 15, 22, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    let edits = e.chat.edits.lock().unwrap().clone();
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert!(edits[0].2.ends_with("The minutes are filed."), "{edits:?}");
    // and then no more: not at the close either (after a quiet hour)
    e.tick(at(2026, 11, 15, 23, 0)).await;
    e.tick(at(2026, 11, 15, 23, 1)).await;
    assert!(closed(e, NOV15));
    assert_eq!(e.chat.edits.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn two_changes_of_the_decisions_on_one_day_are_two_blocks() {
    let mut t = setup(vec![plenum("house", "House plenum", ROOM)]);
    t.engine.minutes.wait_days = 0;
    let e = &t.engine;
    pages_made(e).await;
    e.tick(at(2026, 11, 16, 9, 0)).await;
    e.tick(at(2026, 11, 16, 9, 1)).await;
    assert!(closed(e, NOV15));
    let now = at(2026, 11, 16, 12, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    let anna = person("Anna").id;
    for (hour, month) in [(13, "Februar"), (14, "März")] {
        let at = at(2026, 11, 16, hour, 0);
        let body = SAMPLE.replace("Januar", month);
        e.edited(&room(), "$m1", &anna, "Anna", &body, at, at).await;
    }
    let d = e.wiki.by_title("House plenum: Decisions").unwrap().text;
    assert!(d.contains("(updated 16 Nov 2026, 13:00)") && d.contains("im Februar"));
    assert!(d.contains("(updated 16 Nov 2026, 14:00)") && d.contains("im März"));
}

#[tokio::test]
async fn a_meetings_own_publication_survives_a_new_calendar_id() {
    let t = setup(vec![plenum("house", "House plenum", ROOM)]);
    let e = &t.engine;
    let now = at(2026, 11, 20, 10, 0);
    for line in ["!minutes confidential 15.12.", "!minutes link 1.12."] {
        let cmd = crate::commands::parse_for(line, &[]).unwrap();
        e.command(&room(), &person("Anna"), cmd, now).await;
    }
    // a "this and all future" change: a new ID on the same day, another time; the 1st is gone
    {
        let mut st = e.state.lock().await;
        let ps = st.plenums.get_mut("house").unwrap();
        assert!(ps.meetings["house#2026-12-15"].publication.is_some());
        ps.occurrences.retain(|o| o.id != "house#2026-12-01");
        for o in ps
            .occurrences
            .iter_mut()
            .filter(|o| o.id == "house#2026-12-15")
        {
            *o = occ("house#new-2026-12-15", "2026-12-15 18:00");
        }
    }
    e.tick(at(2026, 11, 20, 10, 1)).await;
    e.tick(at(2026, 11, 20, 10, 2)).await;
    let notes = e.chat.admin_notes.lock().unwrap().clone();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].1.contains("Tuesday, 1 December 2026") && notes[0].1.contains("link"),
        "{notes:?}"
    );
    e.tick(at(2026, 12, 12, 18, 0)).await; // the page opens
    let announced = e.chat.texts().last().unwrap().clone();
    assert!(
        announced
            .starts_with("🔒 **House plenum** on Tuesday, 15 December 2026 at 18:00: confidential"),
        "{announced}"
    );
    edit_page(e, "House plenum 2026-12-15", |t| {
        t.push_str("\nDecision: Kompost kommt.\n")
    });
    e.tick(at(2026, 12, 16, 9, 0)).await;
    e.tick(at(2026, 12, 16, 9, 1)).await;
    assert!(closed(e, "house#new-2026-12-15"));
    let last = e.chat.texts().last().unwrap().clone();
    assert!(
        last.contains("confidential") && !last.contains("Kompost"),
        "{last}"
    );
    assert_eq!(e.chat.admin_notes.lock().unwrap().len(), 1, "told once");
}

#[tokio::test]
async fn a_carried_topic_the_bot_cannot_see_on_the_page_is_written_once() {
    let t = setup(vec![plenum("house", "House plenum", ROOM)]);
    let e = &t.engine;
    pages_made(e).await;
    top(e, "Werkzeugregal", at(2026, 11, 13, 10, 0)).await;
    // a template with the marker, but its topics under another heading
    edit_page(e, "House plenum: Template", |t| {
        *t = t.replace("## Topics", "## What we talk about")
    });
    edit_page(e, "House plenum 2026-11-15", |t| {
        t.push_str("\nDecision: Weiter so.\n")
    });
    e.tick(at(2026, 11, 16, 9, 0)).await;
    e.tick(at(2026, 11, 16, 9, 1)).await;
    assert!(closed(e, NOV15));
    assert_eq!(e.state.lock().await.plenums["house"].open_topics.len(), 1);
    for minute in 0..5 {
        e.tick(at(2026, 11, 28, 19, minute)).await;
    }
    let next = e.wiki.by_title("House plenum 2026-12-01").unwrap().text;
    assert_eq!(next.matches("### Werkzeugregal").count(), 1, "{next}");
    assert!(e.state.lock().await.plenums["house"].open_topics.is_empty());
}

#[test]
fn the_help_has_the_chat_minutes() {
    let h = help(true);
    for cmd in [
        "`!minutes` as a reply",
        "`!minutes undo`",
        "`!minutes template`",
        "Protokoll",
    ] {
        assert!(h.contains(cmd), "{cmd}");
    }
}

#[tokio::test]
async fn ten_a_day_and_no_more() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    for i in 0..12 {
        let body = format!("Minutes\nnumber {i}\nline\nline");
        e.message(&room(), msg(&format!("$m{i}"), "Bot", &body, now), now)
            .await;
    }
    {
        let st = e.state.lock().await;
        assert_eq!(
            st.minutes.plenums["house"].filings["house#2026-11-15"]
                .messages
                .len(),
            10
        );
    }
    // a move counts too, and is refused over the limit
    let m0 = msg("$m0", "Bot", "Minutes\nnumber 0\nline\nline", now);
    let a = take_reply(e, &person("Bot"), "!minutes 1.11.", m0, now).await;
    assert!(a.starts_with("⏳"), "{a}");

    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    for i in 0..9 {
        let body = format!("Minutes\nnumber {i}\nline\nline");
        e.message(&room(), msg(&format!("$m{i}"), "Bot", &body, now), now)
            .await;
    }
    let m0 = msg("$m0", "Bot", "Minutes\nnumber 0\nline\nline", now);
    assert_eq!(
        take_reply(e, &person("Bot"), "!minutes 1.11.", m0, now).await,
        ""
    );
    let body = "Minutes\nnumber 9\nline\nline";
    e.message(&room(), msg("$m9", "Bot", body, now), now).await;
    let st = e.state.lock().await;
    let f = &st.minutes.plenums["house"].filings["house#2026-11-15"];
    assert!(!f.messages.iter().any(|t| t.event == "$m9"), "the eleventh");
}

/// Full minutes (the fixture, invented content; CHAT-MINUTES.md §10) posted in the chat for a
/// meeting: one page, their section in it, and the box at a glance after the close.
#[tokio::test]
async fn the_full_minutes_make_one_page_and_its_box() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let docs_before = e.wiki.docs.lock().unwrap().len();
    let body = include_str!("../../record/fixtures/plenum-full.md").replace(
        "Protokoll Hausplenum 22.11.2026",
        "Protokoll Hausplenum 15.11.2026",
    );
    let now = at(2026, 11, 15, 22, 0);
    e.message(&room(), msg("$m1", "Anna", &body, now), now)
        .await;
    assert_eq!(
        e.wiki.docs.lock().unwrap().len(),
        docs_before,
        "no document more"
    );
    assert_eq!(copies(e).len(), 1);
    // an edit: still one section
    let edited = body.replace("Live-Band", "Live-Band (zu laut)");
    let later = at(2026, 11, 15, 22, 10);
    e.edited(
        &room(),
        "$m1",
        &person("Anna").id,
        "Anna",
        &edited,
        later,
        later,
    )
    .await;
    let c = copies(e);
    assert_eq!(c.len(), 1);
    assert!(c[0].text.contains("zu laut"));
    assert_eq!(e.wiki.docs.lock().unwrap().len(), docs_before);
    e.tick(at(2026, 11, 15, 23, 15)).await;
    e.tick(at(2026, 11, 15, 23, 16)).await;
    assert!(closed(e, NOV15));
    let page = e.wiki.by_title("House plenum 2026-11-15").unwrap().text;
    let glance = &page[..page.find(page::SECTION_MARK).unwrap()];
    for want in [
        "✅ Decided: ein Geschirrspüler",
        "🤝 Compromise: Gartenparty: Party am 20.6.",
        "❌ Rejected: Gartenparty: Live-Band (zu laut)",
        "📌 Tasks: Ben – Elektriker beauftragen",
        "unterstützende Person gesucht (meldet euch bei Anna)",
        "❓ Open questions: Garden Tools: Wer verwaltet das Werkzeug-Budget?",
        "⏭️ On the next page:",
    ] {
        assert!(glance.contains(want), "{want}: {glance}");
    }
    // the section stays, once; its text is not read twice
    assert_eq!(page.matches(page::SECTION_MARK).count(), 1);
    let st = e.state.lock().await;
    let ds: Vec<&str> = st.plenums["house"]
        .decisions
        .iter()
        .map(|d| d.text.as_str())
        .collect();
    assert_eq!(
        ds.iter()
            .filter(|d| d.contains("Geschirrspüler für Küche 3"))
            .count(),
        1,
        "{ds:?}"
    );
}

/// Minutes filed before the one-page minutes: a copy of their own below the meeting's page
/// (the state and the wiki as the version before left them).
async fn legacy_copy(
    e: &Engine<FakeWiki, FakeChat>,
    key: &str,
    day: (i32, u32, u32),
    body: &str,
) -> String {
    let now = at(day.0, day.1, day.2 + 1, 10, 0);
    let event = format!("$legacy-{key}");
    e.message(&room(), msg(&event, "Anna", body, now), now)
        .await;
    let page_id = {
        let st = e.state.lock().await;
        st.minutes.plenums["house"].filings[key]
            .page
            .clone()
            .unwrap()
    };
    // the section off the page, a copy of its own instead
    edit_page_by_id(e, &page_id, |t| {
        let r = page::chat_section(t).unwrap();
        t.replace_range(r.range, "");
    });
    let copy_text = format!(":::info\nCopy of the minutes Anna posted in the chat.\n:::\n\n{body}");
    let parent = if key.starts_with("day:") {
        e.wiki.by_title("House plenum: Minutes").unwrap().id
    } else {
        page_id.clone()
    };
    let title = format!(
        "House plenum {}-{:02}-{:02}: Chat minutes",
        day.0, day.1, day.2
    );
    let copy = e
        .wiki
        .create_doc(
            &uuid::Uuid::new_v4().to_string(),
            "col-0",
            Some(&parent),
            &title,
            &copy_text,
        )
        .await
        .unwrap();
    let mut st = e.state.lock().await;
    let f = st
        .minutes
        .plenums
        .get_mut("house")
        .unwrap()
        .filings
        .get_mut(key)
        .unwrap();
    f.doc_id = copy.id.clone();
    f.page = None;
    f.pairs.clear();
    f.notice = None;
    f.seen = None;
    f.checked_at = None;
    f.day_page = false;
    f.created = true;
    f.written = Some(former::fingerprint(&copy_text));
    f.url = Some(copy.url.clone());
    f.title = Some(title);
    copy.id
}

fn edit_page_by_id(e: &Engine<FakeWiki, FakeChat>, id: &str, f: impl FnOnce(&mut String)) {
    let mut docs = e.wiki.docs.lock().unwrap();
    let (d, _) = docs.iter_mut().find(|(d, del)| !del && d.id == id).unwrap();
    f(&mut d.text);
    d.untouched = false;
}

async fn admin_says(e: &Engine<FakeWiki, FakeChat>, cmd: &str, now: DateTime<Utc>) -> String {
    let cmd = crate::commands::parse_for(cmd, &[]).unwrap();
    e.answer(
        &room(),
        &person("Admin"),
        cmd,
        Origin::default(),
        now,
        Scope::AdminDm,
    )
    .await
    .join("\n\n")
}

#[tokio::test]
async fn migrate_moves_the_bots_own_copies_and_names_the_changed_ones() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let meeting_copy = legacy_copy(e, NOV15, (2026, 11, 15), SAMPLE).await;
    let day_body =
        "Minutes 20.11.\nA spontaneous meeting\nin the garden\nDecision: a party in June";
    let day_copy = legacy_copy(e, "day:2026-11-20", (2026, 11, 20), day_body).await;
    // an edit of a legacy filing's message reaches no copy (it waits for the migration)
    let writes = *e.wiki.writes.lock().unwrap();
    let edited = SAMPLE.replace("Werkzeugregal", "Werkzeugregal und Leiter");
    let now = at(2026, 11, 22, 10, 0);
    e.edited(
        &room(),
        &format!("$legacy-{NOV15}"),
        &person("Anna").id,
        "Anna",
        &edited,
        now,
        now,
    )
    .await;
    assert_eq!(*e.wiki.writes.lock().unwrap(), writes);
    assert!(copies(e).is_empty());
    // and the thread says so, once
    let said = |e: &Engine<FakeWiki, FakeChat>| {
        (replies(e).iter())
            .filter(|r| r.starts_with("📦 These minutes are still a wiki document of their own"))
            .count()
    };
    assert_eq!(said(e), 1, "{:?}", replies(e));
    e.tick(at(2026, 11, 22, 10, 1)).await;
    assert_eq!(said(e), 1);

    // in a plenum's room: refused
    let cmd = crate::commands::parse_for("!minutes migrate", &[]).unwrap();
    let a = e
        .answer(
            &room(),
            &person("Admin"),
            cmd,
            Origin::default(),
            now,
            Scope::Room,
        )
        .await;
    assert!(a[0].starts_with("⛔"), "{a:?}");

    // the dry run: says what would happen, writes nothing
    let writes = *e.wiki.writes.lock().unwrap();
    let a = admin_says(e, "!minutes migrate", now).await;
    assert!(
        a.starts_with("🔎 Dry run, nothing changed: 2 would move"),
        "{a}"
    );
    assert!(
        a.contains("→ a section of [House plenum 2026-11-15]"),
        "{a}"
    );
    assert!(
        a.contains("→ the day's page \"House plenum 2026-11-20\""),
        "{a}"
    );
    assert_eq!(*e.wiki.writes.lock().unwrap(), writes);

    // applied: one page per meeting, the copy archived (not deleted)
    let a = admin_says(e, "!minutes migrate apply", now).await;
    assert!(a.starts_with("📦 Chat minutes migrated: 2 moved"), "{a}");
    let page = e.wiki.by_title("House plenum 2026-11-15").unwrap();
    let r = page::chat_section(&page.text).expect("the section");
    assert!(
        page.text[r.body].contains("Werkzeugregal und Leiter"),
        "as the message reads now"
    );
    assert!(doc_by_id(e, &meeting_copy).unwrap().archived);
    assert!(e.wiki.deleted.lock().unwrap().is_empty());
    let day = doc_by_id(e, &day_copy).unwrap();
    assert_eq!(day.title, "House plenum 2026-11-20");
    assert!(
        !day.archived && page::chat_section(&day.text).is_some(),
        "{}",
        day.text
    );
    assert!(!day.text.contains("Copy of the minutes"), "{}", day.text);
    // from now on edits reach the section
    let later = at(2026, 11, 22, 11, 0);
    let again = edited.replace("im Januar", "im Februar");
    e.edited(
        &room(),
        &format!("$legacy-{NOV15}"),
        &person("Anna").id,
        "Anna",
        &again,
        later,
        later,
    )
    .await;
    assert!(copies(e).iter().any(|c| c.text.contains("im Februar")));
    // nothing left
    let a = admin_says(e, "!minutes migrate", later).await;
    assert!(a.starts_with("✅ No chat minutes"), "{a}");
}

#[tokio::test]
async fn migrate_leaves_a_copy_people_changed() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let copy = legacy_copy(e, NOV15, (2026, 11, 15), SAMPLE).await;
    edit_page_by_id(e, &copy, |t| t.push_str("\n\nAdded in the wiki by Ben."));
    let now = at(2026, 11, 22, 10, 0);
    let a = admin_says(e, "!minutes migrate apply", now).await;
    assert!(
        a.contains("0 moved into their page, 1 left as they are"),
        "{a}"
    );
    assert!(
        a.contains("⚠️ House plenum 2026-11-15: its copy was changed in the wiki"),
        "{a}"
    );
    let c = doc_by_id(e, &copy).unwrap();
    assert!(!c.archived && c.text.contains("Added in the wiki by Ben."));
    assert!(copies(e).is_empty(), "no section beside it: nothing twice");
}

// ---------------------------------------------------------------------------------------
// Attacks on the invariants of docs/adr/0001-one-page-minutes.md (independent review).

/// The page of the meeting of 15 November.
fn nov15_page(e: &Engine<FakeWiki, FakeChat>) -> String {
    e.wiki.by_title("House plenum 2026-11-15").unwrap().text
}

/// The section's minutes (without its notice and rule) on the page of 15 November.
fn nov15_body(e: &Engine<FakeWiki, FakeChat>) -> String {
    let page = nov15_page(e);
    let s = page::chat_section(&page).expect("a section");
    page[s.body].to_owned()
}

#[tokio::test]
async fn a_withdrawal_whose_answer_was_lost_can_be_filed_again() {
    // invariant 5: a step repeated after a lost answer changes nothing it should not; here
    // the removal of the section landed, its answer did not
    for lose in ["answer", "read"] {
        let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
        let e = &t.engine;
        pages_made(e).await;
        let now = at(2026, 11, 16, 10, 0);
        let m1 = msg("$m1", "Anna", SAMPLE, now);
        e.message(&room(), m1.clone(), now).await;
        assert_eq!(copies(e).len(), 1);
        match lose {
            "answer" => *e.wiki.lose_answer.lock().unwrap() = true,
            _ => *e.wiki.fail.lock().unwrap() = true,
        }
        let a = take_reply(
            e,
            &person("Anna"),
            "!minutes undo",
            m1.clone(),
            at(2026, 11, 16, 10, 5),
        )
        .await;
        assert!(a.starts_with("↩️"), "{lose}: {a}");
        *e.wiki.fail.lock().unwrap() = false;
        for min in 6..9 {
            e.tick(at(2026, 11, 16, 10, min)).await;
        }
        assert!(copies(e).is_empty(), "{lose}: off the page");
        let f = filing_of(e, NOV15);
        assert!(!f.adopted && !f.created && !f.pending, "{lose}: {f:?}");
        // taken again: on the page again, as the message reads
        let a = take_reply(e, &person("Anna"), "!minutes", m1, at(2026, 11, 16, 10, 20)).await;
        assert!(!a.contains("❌"), "{lose}: {a}");
        e.tick(at(2026, 11, 16, 10, 21)).await;
        let c = copies(e);
        assert_eq!(c.len(), 1, "{lose}: {c:?}");
        assert!(c[0].text.contains("Beschluss: Räder"), "{lose}");
        let f = filing_of(e, NOV15);
        assert!(f.created && !f.adopted && !f.ahead, "{lose}: {f:?}");
        assert!(
            !replies(e).iter().any(|r| r == ADOPTED),
            "{lose}: {:?}",
            replies(e)
        );
    }
}

#[tokio::test]
async fn a_rule_a_notice_line_and_code_in_a_message_stay_inside_their_section() {
    // a `:::` line opens a notice, and a rule would make the line above it a heading in the
    // wiki: neither comes from a message
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let body = "Protokoll Hausplenum 15.11.\nFahrradkeller: zu voll\n---\n***\nGarten\n:::warning\nnot a notice\n:::\n```\nconfig:\n---\n- a\n:::\n```\nBeschluss: Räder in die Werkstatt\nEnde";
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", body, now), now).await;
    let page = nov15_page(e);
    let section = nov15_body(e);
    // everything of the message is in the section, the code block whole
    for want in [
        "zu voll",
        "Garten",
        "not a notice",
        "config:",
        "- a",
        "Beschluss: Räder",
        "Ende",
    ] {
        assert!(section.contains(want), "{want}: {section}");
    }
    assert!(
        section.contains("config:\n---\n- a\n:::\n```"),
        "the code block keeps its lines: {section}"
    );
    let f = filing_of(e, NOV15);
    assert!(!f.ahead && !f.adopted, "nobody touched it: {f:?}");
    // (a line above `---` is a heading in Markdown, as the room shows it: the decision's topic)
    assert_eq!(
        f.read.decisions,
        ["Fahrradkeller: zu voll: Räder in die Werkstatt"]
    );
    // an edit goes in, a withdrawal leaves nothing of it behind
    let anna = person("Anna").id;
    let later = at(2026, 11, 16, 10, 5);
    e.edited(
        &room(),
        "$m1",
        &anna,
        "Anna",
        &body.replace("Ende", "Schluss"),
        later,
        later,
    )
    .await;
    assert!(nov15_body(e).contains("Schluss") && !filing_of(e, NOV15).ahead);
    e.redacted(&room(), "$m1", at(2026, 11, 16, 10, 6)).await;
    let after = nov15_page(e);
    for gone in ["zu voll", "Garten", "config:", "Schluss", "not a notice"] {
        assert!(!after.contains(gone), "{gone} left behind: {after}");
    }
    assert!(page.len() > after.len());
}

#[tokio::test]
async fn duplicate_lines_and_a_person_changing_one_of_them() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let body = "Protokoll\nAbstimmung:\n- ja\n- ja\n- ja\nBeschluss: Räder in die Werkstatt";
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", body, now), now).await;
    // Ben changes the second "ja" in the wiki
    edit_copy(e, |t| {
        let i = t.match_indices("- ja").nth(1).unwrap().0;
        t.replace_range(i..i + 4, "- nein (Ben)");
    });
    // Anna takes one "ja" out of her message, and changes the decision
    let anna = person("Anna").id;
    let later = at(2026, 11, 16, 10, 5);
    let edited = "Protokoll\nAbstimmung:\n- ja\n- ja\nBeschluss: Räder in den Keller";
    e.edited(&room(), "$m1", &anna, "Anna", edited, later, later)
        .await;
    let section = nov15_body(e);
    assert!(section.contains("- nein (Ben)"), "{section}");
    assert!(section.contains("in den Keller"), "{section}");
    // the message's two lines are there (one of them may be Ben's neighbour)
    assert!(section.matches("- ja").count() >= 1, "{section}");
    let f = filing_of(e, NOV15);
    assert!(f.ahead, "{f:?}");
}

#[tokio::test]
async fn a_message_that_shrinks_to_nothing_and_grows_again() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    let first = nov15_page(e);
    let anna = person("Anna").id;
    // nothing left but the first line (which the page's title says): an empty section
    let at1 = at(2026, 11, 16, 10, 5);
    e.edited(
        &room(),
        "$m1",
        &anna,
        "Anna",
        "Protokoll Hausplenum 15.11.",
        at1,
        at1,
    )
    .await;
    assert_eq!(copies(e).len(), 1, "the section stays, empty");
    assert!(!nov15_body(e).contains("Fahrradkeller"));
    assert!(filing_of(e, NOV15).read.decisions.is_empty());
    let f = filing_of(e, NOV15);
    assert!(!f.ahead && !f.adopted, "{f:?}");
    // and back: the page is what it was, but for the time of the edit in the notice
    let at2 = at(2026, 11, 16, 10, 10);
    e.edited(&room(), "$m1", &anna, "Anna", SAMPLE, at2, at2)
        .await;
    let back = nov15_page(e);
    assert_eq!(
        back.replace(", edited at 10:10", ""),
        first,
        "nothing grew or went missing"
    );
    let f = filing_of(e, NOV15);
    assert!(
        !f.ahead && !f.adopted && f.read.decisions.len() == 1,
        "{f:?}"
    );
}

#[tokio::test]
async fn round_trips_with_people_writing_in_between_never_grow_the_page() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    edit_copy(e, |t| t.push_str("\n\nA line by Ben."));
    let anna = person("Anna").id;
    let a = SAMPLE.replace("Werkzeugregal", "Werkzeugregal und Leiter");
    let mut sizes = Vec::new();
    for i in 0..12u32 {
        let when = at(2026, 11, 16, 11, i * 2);
        let text = if i % 2 == 0 { a.as_str() } else { SAMPLE };
        e.edited(&room(), "$m1", &anna, "Anna", text, when, when)
            .await;
        e.tick(when + Duration::minutes(1)).await;
        sizes.push(nov15_page(e).lines().count());
    }
    assert!(
        sizes.windows(3).all(|w| w[0] == w[2]),
        "the page grows: {sizes:?}"
    );
    let page = nov15_page(e);
    assert_eq!(page.matches("A line by Ben.").count(), 1, "{page}");
    assert_eq!(page.matches(page::SECTION_MARK).count(), 1, "{page}");
    assert_eq!(copies(e).len(), 1);
}

#[tokio::test]
async fn a_rule_people_put_into_the_section_in_the_wiki_does_not_end_it() {
    // people separate topics with a rule when they tidy minutes in the wiki: the section
    // goes on to its own end line, and the lines below the rule are still the message's
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    edit_copy(e, |t| {
        *t = t.replacen("Beschluss: Räder", "---\n\nBeschluss: Räder", 1);
    });
    let section = nov15_body(e);
    assert!(
        section.contains("---") && section.ends_with("Vertagt: Werkzeugregal"),
        "{section}"
    );
    // an edit of a line below the rule lands, nothing is taken for deleted by people
    let anna = person("Anna").id;
    let later = at(2026, 11, 16, 10, 5);
    let edited = SAMPLE.replace("Werkzeugregal", "Werkzeugregal und Leiter");
    e.edited(&room(), "$m1", &anna, "Anna", &edited, later, later)
        .await;
    let section = nov15_body(e);
    assert!(
        section.contains("Vertagt: Werkzeugregal und Leiter"),
        "{section}"
    );
    assert!(section.contains("---\n\nBeschluss: Räder"), "{section}");
    let f = filing_of(e, NOV15);
    assert!(f.skipped.is_empty() && !f.adopted, "{f:?}");
    assert_eq!(nov15_page(e).matches(page::SECTION_END).count(), 1);
}

#[tokio::test]
async fn a_message_with_the_sections_end_line_in_it_cannot_end_the_section() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let body = format!(
        "Protokoll Hausplenum 15.11.\nFahrradkeller: zu voll\n{}\nBeschluss: Räder in die Werkstatt",
        page::SECTION_END
    );
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", &body, now), now)
        .await;
    let section = nov15_body(e);
    assert!(
        section.contains("zu voll") && section.ends_with("Beschluss: Räder in die Werkstatt"),
        "{section}"
    );
    let f = filing_of(e, NOV15);
    assert!(!f.ahead && !f.adopted, "nobody touched it: {f:?}");
    // withdrawn, nothing of it is left behind
    e.redacted(&room(), "$m1", at(2026, 11, 16, 10, 6)).await;
    let after = nov15_page(e);
    assert!(
        !after.contains("zu voll")
            && !after.contains("Werkstatt")
            && !after.contains("End of the minutes"),
        "{after}"
    );
}

#[tokio::test]
async fn minutes_pasted_from_a_page_with_its_marker_lines_stay_a_section() {
    // someone copies a page of the wiki, the bot's marker lines with it, into the room
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let body = format!(
        "Protokoll Hausplenum 15.11.\n{}\nFahrradkeller: zu voll\n{}\nBeschluss: Räder in die Werkstatt\n{}",
        page::RESULT_MARKER,
        page::TOPIC_MARKER,
        page::PDF_LINE
    );
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", &body, now), now)
        .await;
    let f = filing_of(e, NOV15);
    assert!(f.created && !f.adopted && !f.ahead, "{f:?}");
    let section = nov15_body(e);
    assert!(
        section.contains("zu voll") && section.contains("Beschluss: Räder in die Werkstatt"),
        "{section}"
    );
    // the page's own marker is still the one the close finds
    assert_eq!(nov15_page(e).matches(page::RESULT_MARKER).count(), 1);
    // an edit still reaches the section
    let anna = person("Anna").id;
    let later = at(2026, 11, 16, 10, 5);
    let edited = body.replace("zu voll", "viel zu voll");
    e.edited(&room(), "$m1", &anna, "Anna", &edited, later, later)
        .await;
    assert!(nov15_body(e).contains("viel zu voll"), "{}", nov15_page(e));
    assert!(!filing_of(e, NOV15).adopted);
}

#[tokio::test]
async fn a_section_without_its_end_line_never_swallows_the_pages_topics() {
    // someone deletes the line that ends the section; the page has another one further
    // down (pasted there with other text)
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    top(e, "Garten", at(2026, 11, 13, 10, 0)).await;
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    edit_page(e, "House plenum 2026-11-15", |t| {
        let s = page::chat_section(t).unwrap();
        let end = t[s.range.clone()].rfind(page::SECTION_END).unwrap() + s.range.start;
        t.replace_range(end..end + page::SECTION_END.len(), "");
        t.push_str(&format!(
            "\n\nNotes of the garden group\n\n{}",
            page::SECTION_END
        ));
    });
    let page = nov15_page(e);
    if let Some(s) = page::chat_section(&page) {
        let body = &page[s.body];
        assert!(
            !body.contains("Garten") && !body.contains(page::TOPIC_MARKER),
            "the page's topics are no chat minutes: {body}"
        );
    }
    // the page's topics are still read as the page's
    assert!(
        page::topics(&page).iter().any(|t| t.title() == "Garten"),
        "{page}"
    );
}

#[tokio::test]
async fn minutes_withdrawn_but_left_on_the_page_are_not_read_as_its_decisions() {
    // the thread says "its decisions and tasks are taken out again": the text that stays on
    // the page because people changed it there must not bring them back at the close
    let mut t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    t.engine.minutes.wait_days = 0;
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 15, 21, 30);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    // (a decision a person changed in the wiki, and one a person added there)
    edit_copy(e, |t| {
        *t = t.replace("im Januar", "im März");
        t.push_str("\n\nBeschluss: Added in the wiki by Ben.");
    });
    e.redacted(&room(), "$m1", at(2026, 11, 15, 21, 40)).await;
    let page = nov15_page(e);
    assert!(
        page.contains("Added in the wiki by Ben.") && page.contains("im März"),
        "{page}"
    );
    assert!(!page.contains("Aufgabe: Anna"), "{page}");
    assert!(e.chat.shown("$re-0").unwrap().contains("taken out again"));
    for (d, h, m) in [(16, 9, 0), (16, 9, 1), (16, 9, 2), (16, 9, 3)] {
        e.tick(at(2026, 11, d, h, m)).await;
    }
    assert!(closed(e, NOV15));
    assert!(decisions_of(e).is_empty(), "{:?}", decisions_of(e));
    let st = e.state.lock().await;
    assert!(st.plenums["house"].open_tasks.is_empty());
}

#[tokio::test]
async fn a_very_long_message_is_filed_and_followed_in_reasonable_time() {
    // a message of 64 KB in short lines: nothing in taking, writing, merging and reading it
    // may grow with the square of its lines
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let lines: Vec<String> = (0..7_500).map(|i| format!("- p{i}")).collect();
    let body = format!("Protokoll Hausplenum 15.11.\n{}", lines.join("\n"));
    assert!(body.len() < 65_536);
    let started = std::time::Instant::now();
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", &body, now), now)
        .await;
    edit_copy(e, |t| *t = t.replacen("- p6000\n", "- p6000 (Ben)\n", 1));
    let anna = person("Anna").id;
    let later = at(2026, 11, 16, 10, 5);
    let edited = body.replace("- p7000\n", "- p7000 edited\n");
    e.edited(&room(), "$m1", &anna, "Anna", &edited, later, later)
        .await;
    for min in 6..25 {
        e.tick(at(2026, 11, 16, 10, min)).await;
    }
    let section = nov15_body(e);
    assert!(section.contains("p6000 (Ben)") && section.contains("p7000 edited"));
    assert!(
        started.elapsed() < std::time::Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn a_change_in_the_wiki_racing_the_close_reaches_the_lists_and_the_box() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 15, 22, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    e.tick(at(2026, 11, 15, 22, 1)).await;
    // Ben saves a change of the decision just while the close writes the result box
    *e.wiki.race.lock().unwrap() = Some(("im Januar".to_owned(), "im März".to_owned()));
    e.tick(at(2026, 11, 15, 23, 0)).await;
    e.tick(at(2026, 11, 15, 23, 1)).await;
    assert!(closed(e, NOV15));
    assert!(nov15_body(e).contains("im März"));
    // read again within a quarter of an hour: the lists, the box and the thread follow the page
    for min in 2..=20 {
        let report = e.tick(at(2026, 11, 15, 23, min)).await;
        assert!(report.failed.is_empty(), "{:?}", report.failed);
    }
    assert_eq!(
        decisions_of(e),
        ["Räder ohne Schild kommen im März in die Werkstatt."]
    );
    let page = nov15_page(e);
    let glance = &page[page::box_range(&page).unwrap()];
    assert!(
        glance.contains("im März") && !glance.contains("im Januar"),
        "{glance}"
    );
    assert!(filing_of(e, NOV15).ahead);
    assert!(e
        .chat
        .shown("$re-0")
        .unwrap()
        .contains("Changed in the wiki since"));
    // one section, one box, no loop
    assert_eq!(page.matches(page::SECTION_MARK).count(), 1);
    assert_eq!(page.matches(page::BOX_TITLE).count(), 1);
    let writes = *e.wiki.writes.lock().unwrap();
    for min in 21..59 {
        e.tick(at(2026, 11, 15, 23, min)).await;
    }
    assert_eq!(*e.wiki.writes.lock().unwrap(), writes);
}

#[tokio::test]
async fn a_page_deleted_and_restored_and_a_section_duplicated_by_a_person() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    // a person copies the whole section and pastes it at the end of the page
    edit_page(e, "House plenum 2026-11-15", |t| {
        let s = page::chat_section(t).unwrap();
        let copy = t[s.range].to_owned();
        t.push_str(&format!("\n\n{copy}"));
    });
    let anna = person("Anna").id;
    let at1 = at(2026, 11, 16, 10, 5);
    e.edited(
        &room(),
        "$m1",
        &anna,
        "Anna",
        &SAMPLE.replace("im Januar", "im Februar"),
        at1,
        at1,
    )
    .await;
    let page = nov15_page(e);
    // the first is the bot's and follows; the person's copy is theirs and stays as it is
    assert_eq!(page.matches("im Februar").count(), 1, "{page}");
    assert_eq!(page.matches("im Januar").count(), 1, "{page}");
    assert!(page.find("im Februar") < page.find("im Januar"), "{page}");
    // the page goes to the trash: the bot waits, makes nothing new and fails no tick
    let id = e.wiki.by_title("House plenum 2026-11-15").unwrap().id;
    e.wiki.docs.lock().unwrap().iter_mut().for_each(|(d, del)| {
        if d.id == id {
            *del = true;
        }
    });
    let at2 = at(2026, 11, 16, 10, 10);
    e.edited(
        &room(),
        "$m1",
        &anna,
        "Anna",
        &SAMPLE.replace("im Januar", "im April"),
        at2,
        at2,
    )
    .await;
    for min in 11..30 {
        let report = e.tick(at(2026, 11, 16, 10, min)).await;
        assert!(report.failed.is_empty(), "{:?}", report.failed);
    }
    let made = e.wiki.docs.lock().unwrap().len();
    assert!(copies(e).is_empty(), "no new page for it");
    let f = filing_of(e, NOV15);
    assert!(f.away && !f.adopted && !f.pending, "{f:?}");
    assert_eq!(replies(e).iter().filter(|r| *r == AWAY).count(), 1);
    // restored: the section follows its message again (the person's pasted copy stays theirs)
    e.wiki.docs.lock().unwrap().iter_mut().for_each(|(d, del)| {
        if d.id == id {
            *del = false;
        }
    });
    for min in 30..50 {
        let report = e.tick(at(2026, 11, 16, 10, min)).await;
        assert!(report.failed.is_empty(), "{:?}", report.failed);
    }
    let page = nov15_page(e);
    assert_eq!(page.matches("im April").count(), 1, "{page}");
    assert_eq!(page.matches("im Januar").count(), 1, "{page}");
    assert!(page.find("im April") < page.find("im Januar"), "{page}");
    assert_eq!(e.wiki.docs.lock().unwrap().len(), made);
    let f = filing_of(e, NOV15);
    assert!(!f.away && !f.adopted && !f.pending, "{f:?}");
}

#[tokio::test]
async fn migrate_never_archives_a_copy_whose_page_took_no_section_and_survives_lost_answers() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let copy = legacy_copy(e, NOV15, (2026, 11, 15), SAMPLE).await;
    // the meeting's page is archived between the dry run and the apply
    let now = at(2026, 11, 22, 10, 0);
    let a = admin_says(e, "!minutes migrate", now).await;
    assert!(a.contains("1 would move"), "{a}");
    let page_id = e.wiki.by_title("House plenum 2026-11-15").unwrap().id;
    e.wiki.docs.lock().unwrap().iter_mut().for_each(|(d, _)| {
        if d.id == page_id {
            d.archived = true;
        }
    });
    for _ in 0..2 {
        let a = admin_says(e, "!minutes migrate apply", now).await;
        assert!(a.contains("⚠️"), "{a}");
        assert!(!doc_by_id(e, &copy).unwrap().archived, "{a}");
    }
    for min in 1..5 {
        e.tick(at(2026, 11, 22, 10, min)).await;
    }
    assert!(!doc_by_id(e, &copy).unwrap().archived);
    assert!(e.wiki.deleted.lock().unwrap().is_empty());

    // a day's copy: the move lands, its answer is lost; run again, it is finished once
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let body = "Minutes 20.11.\nA spontaneous meeting\nin the garden\nDecision: a party in June";
    let copy = legacy_copy(e, "day:2026-11-20", (2026, 11, 20), body).await;
    let docs = e.wiki.docs.lock().unwrap().len();
    *e.wiki.lose_answer.lock().unwrap() = true;
    let a = admin_says(e, "!minutes migrate apply", now).await;
    assert!(a.contains("❌"), "{a}");
    let a = admin_says(e, "!minutes migrate", now).await;
    assert!(a.contains("the day's page already"), "{a}");
    assert!(page::chat_section(&doc_by_id(e, &copy).unwrap().text).is_some());
    let a = admin_says(e, "!minutes migrate apply", now).await;
    assert!(a.contains("1 moved"), "{a}");
    for min in 1..5 {
        e.tick(at(2026, 11, 22, 10, min)).await;
    }
    let a = admin_says(e, "!minutes migrate", now).await;
    assert!(a.starts_with("✅ No chat minutes"), "{a}");
    assert_eq!(e.wiki.docs.lock().unwrap().len(), docs, "no document more");
    let day = doc_by_id(e, &copy).unwrap();
    assert_eq!(day.title, "House plenum 2026-11-20");
    assert_eq!(copies(e).len(), 1);
    let f = filing_of(e, "day:2026-11-20");
    assert!(f.created && !f.adopted && !f.ahead && !f.pending, "{f:?}");
}

#[tokio::test]
async fn a_message_quoting_the_bots_own_lines_is_still_its_section() {
    // the lines that end a section only count where the bot writes them (after a notice's
    // `:::`, or its markers word for word): a message may say the same words
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let body = "Minutes 15.11.\nResult of the plenum: bins in the yard\n📥 Posted in Matrix yesterday, see above\nThe minutes as a PDF: none\nℹ️ These minutes were posted in Matrix and withdrawn there. Not really.\nDecision: bins in the yard";
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", body, now), now).await;
    let anna = person("Anna").id;
    let later = at(2026, 11, 16, 10, 5);
    e.edited(
        &room(),
        "$m1",
        &anna,
        "Anna",
        &format!("{body}\nEnd"),
        later,
        later,
    )
    .await;
    let f = filing_of(e, NOV15);
    assert!(f.created && !f.adopted && !f.ahead, "{f:?}");
    let section = nov15_body(e);
    assert!(section.contains("Result of the plenum: bins") && section.ends_with("End"));
    assert!(page::without_box(&nov15_page(e))
        .find("bins in the yard")
        .is_none());
}

#[tokio::test]
async fn a_quote_right_after_the_title_line_is_carried_over() {
    // the reply fallback is taken off the message once; a quote the minutes start with
    // after their title line is content
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let body = "Protokoll Hausplenum 15.11.\n> Die Tür bleibt zu\n> sagt der Vermieter\n\nBeschluss: Schild an die Tür\nEnde";
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", body, now), now).await;
    let section = nov15_body(e);
    assert!(
        section.contains("Die Tür bleibt zu") && section.contains("sagt der Vermieter"),
        "{section}"
    );
    let f = filing_of(e, NOV15);
    assert!(!f.ahead && !f.adopted, "{f:?}");
}

#[tokio::test]
async fn an_empty_paragraph_outline_wrote_keeps_no_withdrawn_text_on_the_page() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    // Outline's own empty paragraph between two lines, no word of a person
    edit_copy(e, |t| {
        *t = t.replacen("\n\nBeschluss", "\n\n\\\n\nBeschluss", 1)
    });
    e.redacted(&room(), "$m1", at(2026, 11, 16, 10, 5)).await;
    let page = nov15_page(e);
    assert!(!page.contains("Fahrradkeller"), "{page}");
    assert!(!page.contains(minutes::WITHDRAWN_LINE), "{page}");
}
