use super::fakes::*;
use super::*;
use chrono::{Datelike, TimeZone};
use mxbot_common::directory::{Link, Person as DirPerson};

mod areas;
mod close;
mod handovers;
mod meetings;
mod members;
mod pages;
mod pins;
mod publication;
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
