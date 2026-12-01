use super::fakes::*;
use super::*;
use chrono::{Datelike, TimeZone};
use mxbot_common::directory::{Link, Person as DirPerson};

mod publication;

mod meetings;

mod close;

mod handovers;

mod members;

mod areas;

mod settings;

fn plenum(key: &str, name: &str, room: &str) -> Plenum {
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
        messages: crate::config::Messages::All,
        room_settings: true,
        page_after_days: None,
    }
}

fn font_dir() -> Option<String> {
    ["/usr/share/fonts/truetype/dejavu", "/usr/share/fonts/TTF"]
        .into_iter()
        .find(|d| std::path::Path::new(d).join("DejaVuSans.ttf").exists())
        .map(str::to_owned)
}

struct T {
    engine: Engine<FakeWiki, FakeChat>,
    _dir: tempfile::TempDir,
}

fn setup(plenums: Vec<Plenum>) -> T {
    let dir = tempfile::tempdir().unwrap();
    let pdf = match font_dir() {
        Some(font_dir) => PdfConfig {
            enabled: true,
            font_dir,
            post_to_room: true,
        },
        None => PdfConfig {
            enabled: false,
            font_dir: String::new(),
            post_to_room: false,
        },
    };
    let engine = Engine::new(
        plenums,
        "Europe/Berlin".parse().unwrap(),
        FakeWiki::default(),
        FakeChat::default(),
        pdf,
        HashSet::from(["@admin:x".try_into().unwrap()]),
        State::default(),
        dir.path().join("state.json"),
    );
    // Every plenum's calendar: a series on the first Sunday of the month at 19:00.
    {
        let mut st = engine.state.try_lock().unwrap();
        for p in &engine.plenums {
            let ps = st.plenums.entry(p.key.clone()).or_default();
            ps.occurrences = first_sundays(&p.key);
            ps.calendar_read = Some(at(2026, 10, 1, 0, 0));
        }
    }
    T { engine, _dir: dir }
}

/// The first Sundays from October 2026 to June 2027, 19:00 to 21:00, as one series.
fn first_sundays(key: &str) -> Vec<Occurrence> {
    (0..9)
        .map(|i| {
            let month = (9 + i) % 12 + 1;
            let year = if month >= 10 { 2026 } else { 2027 };
            let first = NaiveDate::from_ymd_opt(year, month, 1).unwrap();
            let day =
                first + Duration::days(i64::from((7 - first.weekday().num_days_from_sunday()) % 7));
            occ(&format!("{key}-series#{day}"), &format!("{day} 19:00"))
        })
        .collect()
}

fn occ(id: &str, start: &str) -> Occurrence {
    let start: MeetingKey = start.parse().unwrap();
    Occurrence {
        id: id.into(),
        start,
        end: Some(start.0 + Duration::hours(2)),
    }
}

/// The calendar changed: `f` edits the plenum's occurrences.
async fn calendar(
    e: &Engine<FakeWiki, FakeChat>,
    key: &str,
    f: impl FnOnce(&mut Vec<Occurrence>),
    now: DateTime<Utc>,
) {
    let mut list = e.state.lock().await.plenums[key].occurrences.clone();
    f(&mut list);
    e.apply_calendar(key, list, now).await;
}

/// Berlin local time (CET in November).
fn at(y: i32, m: u32, d: u32, h: u32, min: u32) -> DateTime<Utc> {
    let tz: Tz = "Europe/Berlin".parse().unwrap();
    tz.with_ymd_and_hms(y, m, d, h, min, 0)
        .unwrap()
        .with_timezone(&Utc)
}

fn anna() -> Sender {
    Sender {
        id: "@anna:x".try_into().unwrap(),
        name: "Anna".into(),
    }
}

fn room() -> OwnedRoomId {
    "!house:x".try_into().unwrap()
}

fn cmd(s: &str) -> Command {
    crate::commands::parse(s).unwrap()
}

#[tokio::test]
async fn several_plenums_in_one_room_need_the_key() {
    let t = setup(vec![
        plenum(
            "kitchen-floor-0",
            "Kitchen plenum ground floor",
            "!kitchens:x",
        ),
        plenum("kitchen-floor-3", "Kitchen plenum 3rd floor", "!kitchens:x"),
    ]);
    let e = &t.engine;
    let r: OwnedRoomId = "!kitchens:x".try_into().unwrap();
    let now = at(2026, 10, 20, 12, 0);
    let a = e.command(&r, &anna(), cmd("!top Spülmaschine"), now).await;
    assert!(
        a.contains("several plenums") && a.contains("`kitchen-floor-0`"),
        "{a}"
    );
    let a = e
        .command(
            &r,
            &anna(),
            crate::commands::parse_for(
                "!top kitchen-floor-3 Spülmaschine",
                &["kitchen-floor-0", "kitchen-floor-3"],
            )
            .unwrap(),
            now,
        )
        .await;
    assert!(a.contains("Noted for Kitchen plenum 3rd floor"), "{a}");
    let a = e.command(&room(), &anna(), cmd("!top x"), now).await;
    assert!(a.contains("no plenum"), "{a}");
    // Both get their own template and decision list in the shared collection.
    e.tick(at(2026, 10, 29, 19, 0)).await;
    assert!(e
        .wiki
        .by_title("Kitchen plenum ground floor: Template")
        .is_some());
    assert!(e
        .wiki
        .by_title("Kitchen plenum 3rd floor: Decisions")
        .is_some());
    let og = e
        .wiki
        .by_title("Kitchen plenum 3rd floor 2026-11-01")
        .unwrap();
    assert!(og.text.contains("Spülmaschine"));
    let eg = e
        .wiki
        .by_title("Kitchen plenum ground floor 2026-11-01")
        .unwrap();
    assert!(!eg.text.contains("Spülmaschine"));
}

fn edit_doc(e: &Engine<FakeWiki, FakeChat>, title: &str, f: impl FnOnce(&mut String)) {
    let mut docs = e.wiki.docs.lock().unwrap();
    let (d, _) = docs
        .iter_mut()
        .find(|(d, del)| d.title == title && !del)
        .unwrap();
    f(&mut d.text);
    d.untouched = false; // an edit in Outline sets updatedAt
}

fn delete_doc(e: &Engine<FakeWiki, FakeChat>, title: &str) {
    let mut docs = e.wiki.docs.lock().unwrap();
    docs.iter_mut().find(|(d, _)| d.title == title).unwrap().1 = true;
}

fn kitchen() -> Plenum {
    Plenum {
        key: "kitchen-floor-1".into(),
        name: "Kitchen plenum 1st floor".into(),
        room: "!k1:x".try_into().unwrap(),
        collection: "Kitchen 1st floor".into(),
        group: Some("kitchen-floor-1".into()),
        access: Access::Members,
        ..plenum("kitchen-floor-1", "Kitchen plenum 1st floor", "!k1:x")
    }
}

fn finance() -> Plenum {
    Plenum {
        collection: "Finance group".into(),
        group: Some("finance".into()),
        access: Access::Private,
        ..plenum("finance", "Finance plenum", "!fin:x")
    }
}

/// What the bot shows for Markdown of the engine (sent as `main.rs` sends it), and whom
/// it pings.
fn shown(markdown: &str) -> (String, serde_json::Value) {
    let json = mxbot_common::format::Message::markdown(
        mxbot_common::format::Text::new().trusted_markup(markdown),
    )
    .to_json(None);
    (
        json["formatted_body"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        json["m.mentions"].clone(),
    )
}

// ── The rooms' members (`crate::membership`) ─────────────────────────────────

/// Someone in the directory who has not chosen an account: house account `@<name>:x`.
fn unchosen(name: &str, groups: &[&str]) -> DirPerson {
    let house: OwnedUserId = format!("@{name}:x").as_str().try_into().unwrap();
    DirPerson {
        id: format!("u-{name}"),
        username: name.into(),
        name: String::new(),
        active: true,
        accounts: vec![house.clone()],
        groups: groups.iter().map(|g| (*g).to_owned()).collect(),
        house: Some(house),
        links: Vec::new(),
        choice: Choice::None,
        stay_until: None,
    }
}

/// Someone who chose their house account.
fn resident(name: &str, groups: &[&str]) -> DirPerson {
    let mut p = unchosen(name, groups);
    p.choice = Choice::Account(p.accounts[0].clone());
    p
}

/// `p` with a link, chosen or not.
fn linked(mut p: DirPerson, account: &str, chosen: bool) -> DirPerson {
    let id: OwnedUserId = account.try_into().unwrap();
    p.accounts.push(id.clone());
    p.links.push(Link { id: id.clone() });
    if chosen {
        p.choice = Choice::Account(id);
    }
    p
}

/// A read of the directory at `at` in which `groups` exist.
fn read(people: Vec<DirPerson>, groups: &[&str], at: DateTime<Utc>) -> Snapshot {
    Snapshot {
        people: People::new(people),
        groups: groups.iter().map(|g| (*g).to_owned()).collect(),
        read_at: at.into(),
    }
}

const GROUPS: [&str; 5] = [
    "residents",
    "former-residents",
    "kitchen-floor-1",
    "kitchen-floor-3",
    "finance",
];

/// A read in which every group of the house exists.
fn house_read(people: Vec<DirPerson>, at: DateTime<Utc>) -> Snapshot {
    read(people, &GROUPS, at)
}

async fn sync(e: &Engine<FakeWiki, FakeChat>, s: Snapshot, now: DateTime<Utc>) {
    e.sync_members_after(Ok(s), now).await.unwrap();
}

fn managing(plenums: Vec<Plenum>) -> Engine<FakeWiki, FakeChat> {
    let mut e = setup(plenums).engine;
    e.me = Some("@plenum-bot:x".try_into().unwrap());
    e
}

fn in_room(room: &str, id: &str, admin: bool) -> (String, Member) {
    (
        room.to_owned(),
        Member {
            id: id.try_into().unwrap(),
            admin,
            joined: true,
        },
    )
}

fn members_of(e: &Engine<FakeWiki, FakeChat>, room: &str) -> BTreeSet<String> {
    e.chat
        .members
        .lock()
        .unwrap()
        .iter()
        .filter(|(r, _)| r == room)
        .map(|(_, m)| m.id.to_string())
        .collect()
}

fn set_of(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|s| (*s).to_owned()).collect()
}

fn removed_from(e: &Engine<FakeWiki, FakeChat>, room: &str) -> Vec<String> {
    e.chat
        .removed
        .lock()
        .unwrap()
        .iter()
        .filter(|(r, _, _)| r == room)
        .map(|(_, u, _)| u.clone())
        .collect()
}

fn admin_notes(e: &Engine<FakeWiki, FakeChat>) -> Vec<String> {
    e.chat
        .admin_notes
        .lock()
        .unwrap()
        .iter()
        .map(|(_, t)| t.clone())
        .collect()
}

fn house_with_group() -> Plenum {
    Plenum {
        group: Some("residents".into()),
        ..plenum("house", "House plenum", "!house:x")
    }
}

async fn overview(e: &Engine<FakeWiki, FakeChat>, now: DateTime<Utc>) -> String {
    let admin = Sender {
        id: "@admin:x".try_into().unwrap(),
        name: "Admin".into(),
    };
    let dm: OwnedRoomId = "!admin-dm:x".try_into().unwrap();
    e.command_in(&dm, &admin, cmd("!members"), now, Scope::AdminDm)
        .await
}

// ── What of the minutes goes into the chat ───────────────────────────────────

fn person(id: &str, name: &str) -> Sender {
    Sender {
        id: id.try_into().unwrap(),
        name: name.into(),
    }
}

/// A restart: a new engine from the state file, with the same wiki and a new chat.
async fn restart(t: &mut T) {
    let path = t._dir.path().join("state.json");
    let state = State::load(&path).await.unwrap();
    let old = &mut t.engine;
    let wiki = std::mem::take(&mut old.wiki);
    let (plenums, tz, pdf, admins) = (
        old.plenums.clone(),
        old.tz,
        old.pdf.clone(),
        old.admins.clone(),
    );
    let minutes = old.minutes.clone();
    t.engine = Engine::new(
        plenums,
        tz,
        wiki,
        FakeChat::default(),
        pdf,
        admins,
        state,
        path,
    );
    t.engine.minutes = minutes;
}

// ── Plenum pages (docs/PLENUM-PAGES.md) ─────────────────────────────────────

fn admin() -> Sender {
    Sender {
        id: "@admin:x".try_into().unwrap(),
        name: "Admin".into(),
    }
}

fn quiet() -> Plenum {
    let mut p = plenum("house", "House plenum", "!house:x");
    p.messages = Messages::Quiet;
    p
}

/// The link message of a meeting, as the room shows it now.
async fn link_shown(e: &Engine<FakeWiki, FakeChat>, id: &str) -> String {
    let event = e.state.lock().await.plenums["house"].meetings[id]
        .link
        .clone()
        .expect("a link message")
        .event;
    e.chat.shown(&event).unwrap()
}

#[tokio::test]
async fn quiet_posts_only_the_link_and_edits_it() {
    let t = setup(vec![quiet()]);
    let e = &t.engine;
    let a = e
        .command(&room(), &anna(), cmd("!top Müll"), at(2026, 10, 20, 12, 0))
        .await;
    assert!(a.contains("Noted"), "answers still come: {a}");
    e.tick(at(2026, 10, 29, 19, 0)).await;
    assert_eq!(e.chat.kinds(), [Notice::Link]);
    // moved: the message is edited, no new one
    calendar(
        e,
        "house",
        |l| {
            for o in l.iter_mut().filter(|o| o.id == "house-series#2026-11-01") {
                *o = occ(&o.id.clone(), "2026-11-02 19:00");
            }
        },
        at(2026, 10, 30, 9, 0),
    )
    .await;
    e.tick(at(2026, 10, 30, 9, 0)).await;
    e.tick(at(2026, 10, 30, 9, 1)).await;
    assert_eq!(e.chat.kinds(), [Notice::Link]);
    let shown = link_shown(e, "house-series#2026-11-01").await;
    assert!(
        shown.contains("Monday, 2 November") && shown.contains("moved from"),
        "{shown}"
    );
    // no reminder, nothing after the meeting, no PDF; the page has its result all the same
    for (d, h, m) in [(2, 18, 30), (2, 19, 0), (3, 9, 0), (3, 9, 1), (3, 10, 0)] {
        e.tick(at(2026, 11, d, h, m)).await;
    }
    assert_eq!(e.chat.kinds(), [Notice::Link]);
    assert!(e.chat.files.lock().unwrap().is_empty());
    let doc = e.wiki.by_title("House plenum 2026-11-02").unwrap();
    assert!(page::has_box(&doc.text), "{}", doc.text);
    assert!(
        e.state.lock().await.plenums["house"].meetings["house-series#2026-11-01"]
            .close
            .done
    );
    // the next page: one more link; its cancellation edits it
    e.tick(at(2026, 12, 3, 19, 0)).await;
    assert_eq!(e.chat.kinds(), [Notice::Link, Notice::Link]);
    calendar(
        e,
        "house",
        |l| l.retain(|o| o.id != "house-series#2026-12-06"),
        at(2026, 12, 4, 9, 0),
    )
    .await;
    e.tick(at(2026, 12, 4, 9, 0)).await;
    assert_eq!(e.chat.kinds(), [Notice::Link, Notice::Link]);
    let shown = link_shown(e, "house-series#2026-12-06").await;
    assert!(shown.contains("cancelled"), "{shown}");
    // a setting changed in an admin's direct chat: not said in a quiet room
    let dm: OwnedRoomId = "!dm:x".try_into().unwrap();
    let a = e
        .command_in(
            &dm,
            &admin(),
            crate::commands::parse_for("!plenum set house reminder 60", &["house"]).unwrap(),
            at(2026, 12, 4, 10, 0),
            Scope::AdminDm,
        )
        .await;
    assert!(a.contains("changed"), "{a}");
    assert_eq!(e.chat.kinds(), [Notice::Link, Notice::Link]);
    // switched to all: nothing stale comes now
    let a = e
        .command(
            &room(),
            &anna(),
            cmd("!plenum set messages all"),
            at(2026, 12, 4, 10, 1),
        )
        .await;
    assert!(a.contains("quiet → **all**"), "{a}");
    e.tick(at(2026, 12, 4, 10, 2)).await;
    assert_eq!(e.chat.kinds(), [Notice::Link, Notice::Link]);
    assert!(e.chat.pinged.lock().unwrap().is_empty());
}

#[tokio::test]
async fn all_tags_every_message_and_quiet_passes_only_the_link() {
    for messages in [Messages::All, Messages::Quiet] {
        for notice in [
            Notice::Link,
            Notice::Moved,
            Notice::Reminder,
            Notice::Cancelled,
            Notice::Summary,
            Notice::Pdf,
            Notice::Setting,
        ] {
            assert_eq!(
                sends(messages, notice),
                messages == Messages::All || notice == Notice::Link
            );
        }
    }
}

#[tokio::test]
async fn a_topic_from_a_confidential_meeting_keeps_the_next_one_confidential() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    let now = at(2026, 10, 20, 12, 0);
    e.command(&room(), &anna(), cmd("!minutes confidential"), now)
        .await;
    e.command(
        &room(),
        &anna(),
        cmd("!top Mietschulden\nDetails nur hier."),
        now,
    )
    .await;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    e.tick(at(2026, 11, 2, 9, 0)).await;
    e.tick(at(2026, 11, 2, 9, 1)).await;
    e.tick(at(2026, 12, 3, 19, 0)).await;
    let december = e.wiki.by_title("House plenum 2026-12-06").expect("made");
    assert!(
        december.text.contains("### Mietschulden"),
        "{}",
        december.text
    );
    let announced = e.chat.texts().last().unwrap().clone();
    assert!(
        announced.starts_with("🔒") && !announced.contains("wiki.test"),
        "{announced}"
    );
    let st = e.state.lock().await;
    assert_eq!(
        st.plenums["house"].meetings["house-series#2026-12-06"].publication,
        Some(Publication::Confidential)
    );
}

#[tokio::test]
async fn a_cancelled_pages_topics_move_on_once_its_time_is_over() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    e.command(
        &room(),
        &anna(),
        cmd("!top Garten"),
        at(2026, 10, 29, 20, 0),
    )
    .await;
    calendar(
        e,
        "house",
        |l| l.retain(|o| o.id != "house-series#2026-11-01"),
        at(2026, 10, 30, 9, 0),
    )
    .await;
    e.tick(at(2026, 10, 30, 9, 0)).await;
    e.tick(at(2026, 10, 30, 9, 1)).await;
    assert!(e
        .wiki
        .by_title("House plenum 2026-11-01 (cancelled)")
        .is_some());
    let told = e.chat.texts().len();
    e.tick(at(2026, 11, 1, 22, 0)).await; // over
    {
        let st = e.state.lock().await;
        let ps = &st.plenums["house"];
        assert!(ps.meetings["house-series#2026-11-01"].close.done);
        assert_eq!(ps.open_topics.len(), 1);
    }
    assert_eq!(e.chat.texts().len(), told, "nothing more is said");
    e.tick(at(2026, 12, 3, 19, 0)).await;
    let december = e.wiki.by_title("House plenum 2026-12-06").expect("made");
    assert!(december.text.contains("### Garten"), "{}", december.text);
    // the cancelled page keeps its title
    assert!(e
        .wiki
        .by_title("House plenum 2026-11-01 (cancelled)")
        .is_some());
}

#[tokio::test]
async fn the_next_page_opens_when_the_last_meeting_is_over() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    let a = e
        .command(
            &room(),
            &anna(),
            cmd("!plenum set page_days 40"),
            at(2026, 10, 1, 9, 0),
        )
        .await;
    assert!(a.contains("3 → **40**"), "{a}");
    e.tick(at(2026, 10, 5, 9, 0)).await; // October's meeting is over: November's page
    assert!(e.wiki.by_title("House plenum 2026-11-01").is_some());
    e.tick(at(2026, 10, 30, 9, 0)).await; // December is within 40 days, but not yet
    assert!(e.wiki.by_title("House plenum 2026-12-06").is_none());
    e.tick(at(2026, 11, 2, 9, 0)).await; // November's closing time
    assert!(e.wiki.by_title("House plenum 2026-12-06").is_some());
    // a topic from the chat goes to the page that is open
    let a = e
        .command(&room(), &anna(), cmd("!top Hof"), at(2026, 11, 2, 9, 5))
        .await;
    assert!(a.contains("house-plenum-2026-12-06"), "{a}");
}

#[tokio::test]
async fn a_topic_pushed_into_a_page_made_already_is_there_once() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    // a meeting the next noon: its page opens a day before, while November's is open
    calendar(
        e,
        "house",
        |l| l.push(occ("extra", "2026-11-02 12:00")),
        at(2026, 10, 20, 0, 0),
    )
    .await;
    e.command(
        &room(),
        &anna(),
        cmd("!top Fahrräder"),
        at(2026, 10, 20, 12, 0),
    )
    .await;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    e.tick(at(2026, 11, 1, 12, 0)).await;
    assert!(e.wiki.by_title("House plenum 2026-11-02").is_some());
    let a = e
        .command(
            &admin_room_sender(),
            &admin(),
            cmd("!minutes done"),
            at(2026, 11, 1, 21, 5),
        )
        .await;
    assert!(a.contains("is closed in a moment"), "{a}");
    for m in 6..12 {
        e.tick(at(2026, 11, 1, 21, m)).await;
    }
    let next = e.wiki.by_title("House plenum 2026-11-02").unwrap();
    assert_eq!(
        next.text.matches("### Fahrräder").count(),
        1,
        "{}",
        next.text
    );
    let titles: Vec<String> = page::topics(&next.text).iter().map(|t| t.title()).collect();
    assert_eq!(titles, ["Fahrräder"]);
    assert!(e.state.lock().await.plenums["house"].open_topics.is_empty());
}

fn admin_room_sender() -> OwnedRoomId {
    room()
}

/// The pages of the house plenum in the wiki, by title (deleted ones left out).
fn page_titles(e: &Engine<FakeWiki, FakeChat>) -> Vec<String> {
    let mut t: Vec<String> = (e.wiki.docs.lock().unwrap().iter())
        .filter(|(d, del)| !del && d.title.starts_with("House plenum 20"))
        .map(|(d, _)| d.title.clone())
        .collect();
    t.sort();
    t
}

fn pinned_titles(e: &Engine<FakeWiki, FakeChat>) -> Vec<String> {
    let pins = e.wiki.pins.lock().unwrap().clone();
    let docs = e.wiki.docs.lock().unwrap();
    pins.iter()
        .filter_map(|(_, _, d)| docs.iter().find(|(doc, _)| &doc.id == d))
        .map(|(d, _)| d.title.clone())
        .collect()
}

fn page_after(days: u32) -> Plenum {
    let mut p = plenum("house", "House plenum", "!house:x");
    p.page_after_days = Some(days);
    p
}

/// October's meeting (4 Oct, 19-21) with a topic nobody reaches, closed at 21:05.
async fn october_closed(e: &Engine<FakeWiki, FakeChat>) {
    e.tick(at(2026, 10, 2, 9, 0)).await;
    e.command(
        &room(),
        &anna(),
        cmd("!top Fahrräder"),
        at(2026, 10, 2, 10, 0),
    )
    .await;
    e.command(
        &room(),
        &admin(),
        cmd("!minutes done"),
        at(2026, 10, 4, 21, 5),
    )
    .await;
    for m in 6..12 {
        e.tick(at(2026, 10, 4, 21, m)).await;
    }
    assert!(
        e.state.lock().await.plenums["house"].meetings["house-series#2026-10-04"]
            .close
            .done
    );
}

#[tokio::test]
async fn with_page_after_the_next_page_opens_the_day_after_and_only_once() {
    let mut t = setup(vec![page_after(1)]);
    october_closed(&t.engine).await;
    let e = &t.engine;
    // the minutes are closed, but the next day has not begun
    e.tick(at(2026, 10, 4, 23, 59)).await;
    assert_eq!(page_titles(e), ["House plenum 2026-10-04"]);
    e.tick(at(2026, 10, 5, 0, 0)).await;
    assert_eq!(
        page_titles(e),
        ["House plenum 2026-10-04", "House plenum 2026-11-01"],
        "November's page four weeks before, December's not"
    );
    let nov = e.wiki.by_title("House plenum 2026-11-01").unwrap();
    assert_eq!(nov.text.matches("### Fahrräder").count(), 1, "{}", nov.text);
    // the link message once, and only the open page is pinned
    let links = e
        .chat
        .kinds()
        .iter()
        .filter(|k| **k == Notice::Link)
        .count();
    assert_eq!(links, 2, "October's and November's");
    assert_eq!(pinned_titles(e), ["House plenum 2026-11-01"]);
    // restarts and ticks make nothing twice
    restart(&mut t).await;
    let e = &t.engine;
    for d in 5..20 {
        e.tick(at(2026, 10, d, 12, 0)).await;
    }
    assert_eq!(page_titles(e).len(), 2);
    assert_eq!(
        e.chat.kinds(),
        Vec::<Notice>::new(),
        "no second link message"
    );
    let nov = e.wiki.by_title("House plenum 2026-11-01").unwrap();
    assert_eq!(nov.text.matches("### Fahrräder").count(), 1);
    // a topic from the chat goes onto it at once
    let a = e
        .command(&room(), &anna(), cmd("!top Hof"), at(2026, 10, 6, 9, 0))
        .await;
    assert!(a.contains("house-plenum-2026-11-01"), "{a}");
    // it closes as usual; December's page opens the day after
    e.tick(at(2026, 11, 2, 9, 0)).await;
    for m in 1..6 {
        e.tick(at(2026, 11, 2, 9, m)).await;
    }
    assert!(e.wiki.by_title("House plenum 2026-12-06").is_some());
    assert_eq!(pinned_titles(e), ["House plenum 2026-12-06"]);
}

#[tokio::test]
async fn a_late_close_holds_the_next_page_back() {
    let t = setup(vec![page_after(1)]);
    let e = &t.engine;
    e.tick(at(2026, 10, 2, 9, 0)).await;
    e.command(
        &room(),
        &anna(),
        cmd("!top Fahrräder"),
        at(2026, 10, 2, 10, 0),
    )
    .await;
    // nobody wrote !minutes done: the minutes close 12 hours after the end
    e.tick(at(2026, 10, 5, 8, 59)).await;
    assert!(e.wiki.by_title("House plenum 2026-11-01").is_none());
    for m in 0..6 {
        e.tick(at(2026, 10, 5, 9, m)).await;
    }
    let nov = e
        .wiki
        .by_title("House plenum 2026-11-01")
        .expect("opened at the close");
    assert_eq!(nov.text.matches("### Fahrräder").count(), 1, "{}", nov.text);
    assert!(e.state.lock().await.plenums["house"].open_topics.is_empty());
}

#[tokio::test]
async fn page_after_0_opens_the_next_page_when_the_minutes_close() {
    let t = setup(vec![page_after(0)]);
    october_closed(&t.engine).await;
    assert!(t.engine.wiki.by_title("House plenum 2026-11-01").is_some());
}

#[tokio::test]
async fn a_delay_of_days_and_the_room_setting() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    let a = e
        .command(
            &room(),
            &anna(),
            cmd("!plenum set page_after 3"),
            at(2026, 10, 1, 9, 0),
        )
        .await;
    assert!(a.contains("off → **3**"), "{a}");
    let a = e
        .command(
            &room(),
            &anna(),
            cmd("!plenum settings"),
            at(2026, 10, 1, 9, 1),
        )
        .await;
    assert!(a.contains("`page_after`: **3** (set in this room)"), "{a}");
    october_closed(e).await;
    e.tick(at(2026, 10, 6, 23, 0)).await;
    assert!(e.wiki.by_title("House plenum 2026-11-01").is_none());
    e.tick(at(2026, 10, 7, 0, 0)).await;
    assert!(e.wiki.by_title("House plenum 2026-11-01").is_some());
    // off again: page_days before, as before
    let a = e
        .command(
            &room(),
            &anna(),
            cmd("!plenum set page_after off"),
            at(2026, 11, 1, 22, 0),
        )
        .await;
    assert!(a.contains("3 → **off**"), "{a}");
    for m in 0..6 {
        e.tick(at(2026, 11, 2, 9, m)).await;
    }
    e.tick(at(2026, 11, 20, 9, 0)).await;
    assert!(e.wiki.by_title("House plenum 2026-12-06").is_none());
    e.tick(at(2026, 12, 3, 19, 0)).await;
    assert!(e.wiki.by_title("House plenum 2026-12-06").is_some());
}

#[tokio::test]
async fn a_page_open_for_weeks_follows_a_move_and_a_cancellation() {
    let t = setup(vec![page_after(1)]);
    let e = &t.engine;
    october_closed(e).await;
    e.tick(at(2026, 10, 5, 0, 0)).await;
    // November moves to the 8th: the same page, renamed, announced again
    calendar(
        e,
        "house",
        |l| {
            let o = l
                .iter_mut()
                .find(|o| o.id == "house-series#2026-11-01")
                .unwrap();
            *o = Occurrence {
                id: o.id.clone(),
                ..occ("x", "2026-11-08 19:00")
            };
        },
        at(2026, 10, 10, 9, 0),
    )
    .await;
    e.tick(at(2026, 10, 10, 9, 1)).await;
    assert_eq!(
        page_titles(e),
        ["House plenum 2026-10-04", "House plenum 2026-11-08"]
    );
    let kinds = e.chat.kinds();
    assert_eq!(
        kinds.iter().filter(|k| **k == Notice::Moved).count(),
        1,
        "{kinds:?}"
    );
    // then it is cancelled: its page says so, December's opens at once (the meeting
    // before it is October's), and the cancelled page's topics move once its time is over
    calendar(
        e,
        "house",
        |l| l.retain(|o| o.id != "house-series#2026-11-01"),
        at(2026, 10, 12, 9, 0),
    )
    .await;
    e.tick(at(2026, 10, 12, 9, 1)).await;
    assert_eq!(
        page_titles(e),
        [
            "House plenum 2026-10-04",
            "House plenum 2026-11-08 (cancelled)",
            "House plenum 2026-12-06"
        ]
    );
    assert_eq!(pinned_titles(e), ["House plenum 2026-12-06"]);
    let dec = e.wiki.by_title("House plenum 2026-12-06").unwrap();
    assert_eq!(
        dec.text.matches("### Fahrräder").count(),
        0,
        "still on the cancelled page"
    );
    e.tick(at(2026, 11, 8, 21, 0)).await;
    e.tick(at(2026, 11, 8, 21, 1)).await;
    let dec = e.wiki.by_title("House plenum 2026-12-06").unwrap();
    assert_eq!(dec.text.matches("### Fahrräder").count(), 1, "{}", dec.text);
}

#[tokio::test]
async fn a_series_made_anew_keeps_the_open_page() {
    let t = setup(vec![page_after(1)]);
    let e = &t.engine;
    october_closed(e).await;
    e.tick(at(2026, 10, 5, 0, 0)).await;
    // "this and all future" in Nextcloud: a new event with new IDs, from November at 20:00
    calendar(
        e,
        "house",
        |l| {
            for o in l
                .iter_mut()
                .filter(|o| o.start.date() > NaiveDate::from_ymd_opt(2026, 10, 31).unwrap())
            {
                let day = o.start.date();
                *o = occ(&format!("house-new#{day}"), &format!("{day} 20:00"));
            }
        },
        at(2026, 10, 10, 9, 0),
    )
    .await;
    for m in 1..4 {
        e.tick(at(2026, 10, 10, 9, m)).await;
    }
    assert_eq!(
        page_titles(e),
        ["House plenum 2026-10-04", "House plenum 2026-11-01"]
    );
    let st = e.state.lock().await;
    let ps = &st.plenums["house"];
    let m = &ps.meetings["house-new#2026-11-01"];
    assert!(m.created && !m.cancelled);
    assert_eq!(m.start, Some("2026-11-01 20:00".parse().unwrap()));
    assert!(!ps.meetings.contains_key("house-series#2026-11-01"));
    drop(st);
    assert!(!e.chat.kinds().contains(&Notice::Cancelled));
}

#[tokio::test]
async fn a_meeting_deleted_on_a_day_with_another_is_cancelled_not_merged() {
    let t = setup(vec![page_after(1)]);
    let e = &t.engine;
    calendar(
        e,
        "house",
        |l| l.push(occ("evening", "2026-11-01 21:30")),
        at(2026, 10, 3, 9, 0),
    )
    .await;
    october_closed(e).await;
    e.tick(at(2026, 10, 5, 0, 0)).await;
    assert!(e.wiki.by_title("House plenum 2026-11-01").is_some());
    // the 19:00 meeting is deleted; the one at 21:30 stays a meeting of its own
    calendar(
        e,
        "house",
        |l| l.retain(|o| o.id != "house-series#2026-11-01"),
        at(2026, 10, 10, 9, 0),
    )
    .await;
    e.tick(at(2026, 10, 10, 9, 1)).await;
    let st = e.state.lock().await;
    let ps = &st.plenums["house"];
    assert!(ps.meetings["house-series#2026-11-01"].cancelled);
    assert!(!ps
        .meetings
        .get("evening")
        .is_some_and(|m| m.doc_id == ps.meetings["house-series#2026-11-01"].doc_id));
}

#[tokio::test]
async fn an_event_entered_twice_is_one_meeting() {
    let t = setup(vec![page_after(1)]);
    let e = &t.engine;
    october_closed(e).await;
    e.tick(at(2026, 10, 5, 0, 0)).await;
    calendar(
        e,
        "house",
        |l| l.push(occ("aaa-copy", "2026-11-01 19:00")),
        at(2026, 10, 10, 9, 0),
    )
    .await;
    for d in 10..14 {
        e.tick(at(2026, 10, d, 9, 0)).await;
    }
    assert_eq!(
        page_titles(e),
        ["House plenum 2026-10-04", "House plenum 2026-11-01"]
    );
    let nov = e.wiki.by_title("House plenum 2026-11-01").unwrap();
    assert_eq!(nov.text.matches("### Fahrräder").count(), 1);
}

#[tokio::test]
async fn without_the_pin_right_the_bot_tries_once_per_change() {
    let t = setup(vec![page_after(1)]);
    let e = &t.engine;
    *e.wiki.no_pins.lock().unwrap() = true;
    october_closed(e).await;
    e.tick(at(2026, 10, 5, 0, 0)).await;
    let calls = *e.wiki.pin_calls.lock().unwrap();
    for d in 5..15 {
        e.tick(at(2026, 10, d, 12, 0)).await;
    }
    assert_eq!(*e.wiki.pin_calls.lock().unwrap(), calls);
    assert!(e.wiki.by_title("House plenum 2026-11-01").is_some());
}

#[tokio::test]
async fn a_pin_of_someone_else_stays() {
    let t = setup(vec![page_after(1)]);
    let e = &t.engine;
    e.tick(at(2026, 10, 2, 9, 0)).await;
    let rules = e.state.lock().await.plenums["house"]
        .rules_doc_id
        .clone()
        .unwrap();
    let col = e.state.lock().await.plenums["house"]
        .collection_id
        .clone()
        .unwrap();
    e.wiki
        .pins
        .lock()
        .unwrap()
        .push(("pin-people".into(), col, rules));
    october_closed(e).await;
    e.tick(at(2026, 10, 5, 0, 0)).await;
    let pins = e.wiki.pins.lock().unwrap().clone();
    assert!(pins.iter().any(|(p, _, _)| p == "pin-people"), "{pins:?}");
    assert_eq!(pins.len(), 2, "{pins:?}");
}

#[tokio::test]
async fn a_closed_page_someone_pinned_stays_pinned() {
    let t = setup(vec![page_after(1)]);
    let e = &t.engine;
    october_closed(e).await;
    e.tick(at(2026, 10, 5, 0, 0)).await;
    assert_eq!(pinned_titles(e), ["House plenum 2026-11-01"]);
    // someone pins October's minutes
    let oct = e.wiki.by_title("House plenum 2026-10-04").unwrap();
    let col = e.state.lock().await.plenums["house"]
        .collection_id
        .clone()
        .unwrap();
    e.wiki
        .pins
        .lock()
        .unwrap()
        .push(("pin-people".into(), col, oct.id));
    for m in 0..6 {
        e.tick(at(2026, 11, 2, 9, m)).await;
    }
    assert_eq!(
        pinned_titles(e),
        ["House plenum 2026-10-04", "House plenum 2026-12-06"],
        "November's unpinned by the bot, October's kept"
    );
}

#[tokio::test]
async fn a_copy_of_the_event_keeps_the_meetings_own_publication() {
    let t = setup(vec![page_after(1)]);
    let e = &t.engine;
    october_closed(e).await;
    let a = e
        .command(
            &room(),
            &anna(),
            cmd("!minutes confidential 1.11."),
            at(2026, 10, 4, 22, 0),
        )
        .await;
    assert!(a.starts_with("🔒"), "{a}");
    calendar(
        e,
        "house",
        |l| l.push(occ("aaa-copy", "2026-11-01 19:00")),
        at(2026, 10, 4, 22, 30),
    )
    .await;
    e.tick(at(2026, 10, 5, 0, 0)).await;
    assert_eq!(
        page_titles(e),
        ["House plenum 2026-10-04", "House plenum 2026-11-01"]
    );
    let last = e.chat.sent.lock().unwrap().last().unwrap().1.clone();
    assert!(last.starts_with("🔒"), "{last}");
}

#[test]
fn the_day_after_is_a_local_day() {
    let t = setup(vec![page_after(1)]);
    let e = &t.engine;
    let p = &e.plenums[0];
    // the night the clocks go back (25 Oct 2026) and forward (28 Mar 2027)
    for (day, next) in [
        ("2026-10-24 19:00", (2026, 10, 25)),
        ("2027-03-27 19:00", (2027, 3, 28)),
    ] {
        let m = Meeting {
            start: Some(day.parse().unwrap()),
            ..Default::default()
        };
        assert_eq!(
            e.days_after(p, &m, 1),
            at(next.0, next.1, next.2, 0, 0),
            "{day}"
        );
    }
}

#[tokio::test]
async fn the_result_box_is_written_once_and_given_up_when_it_does_not_stay() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    e.tick(at(2026, 11, 2, 9, 0)).await; // written
    *e.chat.fail.lock().unwrap() = true; // the room fails: the close repeats
    for m in 1..4 {
        e.tick(at(2026, 11, 2, 9, m)).await;
    }
    let doc = e.wiki.by_title("House plenum 2026-11-01").unwrap();
    assert_eq!(doc.text.matches(page::BOX_TITLE).count(), 1, "{}", doc.text);
    *e.chat.fail.lock().unwrap() = false;
    e.tick(at(2026, 11, 2, 9, 5)).await;
    assert!(e.chat.texts().last().unwrap().contains("are closed"));

    // in December the box is lost every time (a race with a browser): given up
    e.tick(at(2026, 12, 3, 19, 0)).await;
    for m in 0..=BOX_ATTEMPTS {
        e.tick(at(2026, 12, 7, 9, m)).await;
        edit_doc(e, "House plenum 2026-12-06", |t| {
            *t = page::without_box(t).replace("\n\n\n", "\n")
        });
    }
    e.tick(at(2026, 12, 7, 9, 30)).await;
    assert!(e.chat.texts().last().unwrap().contains("6 December 2026"));
    assert!(
        e.state.lock().await.plenums["house"].meetings["house-series#2026-12-06"]
            .close
            .done
    );
}
