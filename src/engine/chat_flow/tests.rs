use super::super::fakes::*;
use super::*;
use crate::state::Carried;
use chrono::TimeZone;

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

/// An engine with chat minutes switched on, no PDF, and the plenums' calendars: the 1st
/// and the 15th of November and December 2026, 19:00 to 21:00.
pub fn setup(plenums: Vec<Plenum>) -> T {
    let dir = tempfile::tempdir().unwrap();
    let pdf = PdfConfig {
        enabled: false,
        font_dir: String::new(),
        post_to_room: false,
    };
    let mut engine = Engine::new(
        plenums,
        "Europe/Berlin".parse().unwrap(),
        FakeWiki::default(),
        FakeChat::default(),
        pdf,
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

pub fn copies(e: &Engine<FakeWiki, FakeChat>) -> Vec<Doc> {
    (e.wiki.docs.lock().unwrap().iter())
        .filter(|(d, del)| !del && d.title.ends_with(": Chat minutes"))
        .map(|(d, _)| d.clone())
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
        old.pdf.clone(),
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
async fn a_minutes_message_makes_one_copy_one_reaction_and_one_reply() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 12);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    let c = copies(e);
    assert_eq!(c.len(), 1, "{c:?}");
    assert_eq!(c[0].title, "House plenum 2026-11-15: Chat minutes");
    let page = e.wiki.by_title("House plenum 2026-11-15").unwrap();
    assert_eq!(
        c[0].parent_id.as_deref(),
        Some(page.id.as_str()),
        "below the page"
    );
    assert!(c[0]
        .text
        .contains("Copy of the minutes Anna posted in the chat on 16 Nov 2026, 10:12."));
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
async fn a_restart_between_saving_and_creating_makes_one_copy() {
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

    // made, then a crash before it was saved as made: found again by its ID
    let doc_id = {
        let mut st = e.state.lock().await;
        let f = st
            .minutes
            .plenums
            .get_mut("house")
            .unwrap()
            .filings
            .get_mut("house#2026-11-15")
            .unwrap();
        f.created = false;
        f.pending = true;
        f.doc_id.clone()
    };
    e.tick(at(2026, 11, 16, 10, 4)).await;
    assert_eq!(copies(e).len(), 1);
    assert!(doc_by_id(e, &doc_id).is_some());
    assert_eq!((reactions(e), replies(e).len()), (1, 1));
}

#[tokio::test]
async fn the_reaction_comes_at_once_and_the_reply_with_the_copy() {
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
async fn a_repost_is_refused_and_a_second_message_joins_the_copy() {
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
        c[0].text.contains("(2 messages)") && c[0].text.contains("Teil 2"),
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
    let line = "This meeting has 2 minutes messages; all of them are in the copy. To replace an earlier one, delete it or answer it with `!minutes undo`.";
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
    assert_eq!(c[0].title, "House plenum 2026-11-20: Chat minutes");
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
        assert!(copies(e).is_empty(), "the copy into the trash");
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
    assert_eq!(e.wiki.deleted.lock().unwrap().len(), 4);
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
    assert!(copies(e)[0].text.contains("Protokoll Hausplenum 15.11."));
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
    assert_eq!(copies(e)[0].title, "Garden group 2026-11-15: Chat minutes");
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

fn edit_copy(e: &Engine<FakeWiki, FakeChat>, f: impl FnOnce(&mut String)) {
    let mut docs = e.wiki.docs.lock().unwrap();
    let (d, _) = (docs.iter_mut())
        .find(|(d, del)| !del && d.title.ends_with(": Chat minutes"))
        .unwrap();
    f(&mut d.text);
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
    assert!(c[0].text.contains("(last change 10:40)"));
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

#[tokio::test]
async fn a_copy_changed_in_the_wiki_is_left_alone_and_said_once() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    edit_copy(e, |t| t.push_str("\n\nAdded in the wiki by Ben."));
    let anna = person("Anna").id;
    for (i, min) in [5, 6].into_iter().enumerate() {
        let at = at(2026, 11, 16, 10, min);
        let body = format!("{SAMPLE}\nNachtrag {i}");
        e.edited(&room(), "$m1", &anna, "Anna", &body, at, at).await;
    }
    let c = copies(e);
    assert!(c[0].text.contains("Added in the wiki by Ben.") && !c[0].text.contains("Nachtrag"));
    let r = replies(e);
    assert_eq!(r.len(), 2, "{r:?}");
    assert!(r[1].contains("changed there"), "{}", r[1]);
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
async fn a_copy_deleted_in_the_wiki_is_not_made_again() {
    let t = setup(vec![plenum("house", "House plenum", "!house:example.org")]);
    let e = &t.engine;
    pages_made(e).await;
    let now = at(2026, 11, 16, 10, 0);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, now), now)
        .await;
    {
        let mut docs = e.wiki.docs.lock().unwrap();
        for (d, del) in docs.iter_mut() {
            if d.title.ends_with(": Chat minutes") {
                *del = true;
            }
        }
    }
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
async fn a_copy_archived_in_the_wiki_is_left_alone_and_fails_no_tick() {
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
    let st = e.state.lock().await;
    let f = &st.minutes.plenums["house"].filings[NOV15];
    assert!(f.adopted && !f.pending);
    drop(st);
    assert!(replies(e).iter().any(|r| r == ADOPTED), "{:?}", replies(e));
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
    assert!(copies(e).is_empty(), "into the trash");
    assert_eq!(e.wiki.deleted.lock().unwrap().len(), 1);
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
            .find(|(d, _)| d.title.ends_with(": Chat minutes"))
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
async fn a_copy_edited_in_the_wiki_stays_when_its_message_is_deleted() {
    let t = late_minutes_changed_in_the_wiki(|d, _| {
        d.text.push_str("\n\nAdded in the wiki by Ben.");
        d.untouched = false;
    })
    .await;
    let e = &t.engine;
    e.redacted(&room(), "$m1", at(2026, 11, 16, 13, 0)).await;
    let report = e.tick(at(2026, 11, 16, 13, 1)).await;
    assert!(report.failed.is_empty() && report.unavailable.is_empty());
    let c = copies(e);
    assert_eq!(c.len(), 1, "not into the trash");
    assert!(c[0].text.contains("Added in the wiki by Ben."));
    assert!(e.wiki.deleted.lock().unwrap().is_empty());
    withdrawn_from_the_lists(e).await;
}

#[tokio::test]
async fn an_archived_copy_stays_at_undo_and_fails_no_tick() {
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
async fn a_copy_trashed_in_the_wiki_is_not_deleted_again() {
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
    let copy = &copies(e)[0];
    assert!(
        page.text.contains(&format!(
            "📥 Chat minutes as of 15 Nov 2026, 23:00 (later changes are in the copy): [House plenum 2026-11-15: Chat minutes](https://wiki.test{})",
            copy.url
        )),
        "{}",
        page.text
    );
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

#[test]
fn the_pdf_is_the_page_then_the_copy_as_of_when_it_was_made() {
    let tz: Tz = "Europe/Berlin".parse().unwrap();
    let made = at(2026, 11, 28, 10, 40);
    let copy = ":::info\nCopy of the minutes Anna posted in the chat on 16 Nov 2026, 10:12.\nTo change them, edit the message in the chat: the bot follows.\n:::\n\nProtokoll\n\nx";
    assert_eq!(
        pdf_source("page", copy, made, tz),
        "page\n\n---\n\n## Chat minutes as of 28 Nov 2026, 10:40\n\nCopy of the minutes Anna posted in the chat on 16 Nov 2026, 10:12.\n\nProtokoll\n\nx"
    );
    assert_eq!(pdf_source("page", " ", made, tz), "page");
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
    assert!(d.contains("### [House plenum 2026-11-15: Chat minutes](https://wiki.test/doc/house-plenum-2026-11-15)\n\n* Räder ohne Schild"), "{d}");
    let page = e.wiki.by_title("House plenum 2026-11-15").unwrap();
    assert_eq!(
        page.text.matches("📥 Chat minutes:").count(),
        1,
        "{}",
        page.text
    );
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
    let page = e.wiki.by_title("House plenum 2026-11-15").unwrap();
    assert_eq!(page.text.matches("📥 Chat minutes:").count(), 1);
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
async fn the_copy_follows_its_meeting_when_it_moves() {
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
    assert_eq!(c[0].title, "House plenum 2026-11-16: Chat minutes", "{c:?}");
}

fn ben_is_known(e: &Engine<FakeWiki, FakeChat>) {
    use mxbot_common::directory::{Choice, People, Person};
    let house: OwnedUserId = "@ben:example.org".try_into().unwrap();
    e.set_people(&People::new(vec![Person {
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
}

fn with_pdf(t: &mut T) -> bool {
    let font = ["/usr/share/fonts/truetype/dejavu", "/usr/share/fonts/TTF"]
        .into_iter()
        .find(|d| std::path::Path::new(d).join("DejaVuSans.ttf").exists());
    if let Some(dir) = font {
        t.engine.pdf = PdfConfig {
            enabled: true,
            font_dir: dir.to_owned(),
            post_to_room: true,
        };
    }
    font.is_some()
}

const ROOM: &str = "!house:example.org";

#[tokio::test]
async fn wiki_minutes_in_full_are_one_message_and_pinned() {
    let mut t = setup(vec![plenum("house", "House plenum", ROOM)]);
    let pdf = with_pdf(&mut t);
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
        *t = t.replacen("**Result:**", "**Result:** yellow ones\n\nDecision: We buy yellow bins.\n\n- [ ] @[Ben Berg](mention://m1/user/u1): order them", 1);
        *t = t.replacen("|  |  |  |", "| Anna | Cara | all |", 1);
    });
    e.tick(at(2026, 11, 16, 9, 0)).await;
    e.tick(at(2026, 11, 16, 9, 1)).await;
    assert!(closed(e, NOV15));
    let texts = e.chat.texts();
    let last = texts.last().unwrap();
    assert!(last.starts_with("📋 **Minutes of House plenum**, Sunday, 15 November 2026 at 19:00\n\nFacilitation: Anna · Minutes: Cara · Present: all"), "{last}");
    assert!(last.contains("**Bins**\n- yellow ones\n- Decision: We buy yellow bins.\n- ☐ [Ben Berg](https://matrix.to/#/@ben:example.org): order them"), "{last}");
    assert!(
        last.contains("**Garden** (on the next page)") && last.contains("**Postponed:** Garden")
    );
    assert!(last.contains("**Open tasks**"));
    assert!(last.ends_with("The page: https://wiki.test/doc/house-plenum-2026-11-15"));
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
    if pdf {
        assert!(
            e.chat.files.lock().unwrap().is_empty(),
            "the PDF only in the wiki"
        );
        assert_eq!(e.wiki.attachments.lock().unwrap().len(), 1);
    }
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
        "Minutes House plenum 15 November 2026\nPresent:\nFacilitation:\nMinutes by:\n\n## Bins\n\n## Garden\\_party\n\nDecisions:\n-\n\nTasks:\n-\n\nPostponed:\n-\n\nDone:\n- [ ] Ben: write to the landlord (since 1 Nov 2026)"
    );
    assert!(e.wiki.by_title("House plenum: Chat template").is_some());
    // once: not again at the next ticks, nor after a restart
    e.tick(at(2026, 11, 15, 18, 31)).await;
    e.tick(at(2026, 11, 15, 19, 0)).await;
    assert_eq!(templates(e).len(), 1);

    // posted back as it is: taken, files nothing
    let now = at(2026, 11, 15, 21, 30);
    e.message(&room(), msg("$m1", "Anna", text, now), now).await;
    {
        let st = e.state.lock().await;
        let f = &st.minutes.plenums["house"].filings[NOV15];
        assert_eq!(f.read, Read::default(), "{:?}", f.read);
    }
    assert!(replies(e)[0].contains("No decisions or tasks recognised"));
    // the template message now one line, edited once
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
        assert!(text.contains("Decisions:\n-\n\nTasks:"));
    }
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
        .starts_with("Minutes House plenum 15 November 2026"));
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
