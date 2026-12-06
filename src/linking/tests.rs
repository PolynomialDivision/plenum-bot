//! The linking flow against a fake directory (which applies its writes like the real one,
//! 409 and 422 included) and the engine's fake chat.

use std::sync::Mutex as StdMutex;

use mxbot_common::directory::{Matrix, People, Person, Snapshot};

use super::*;
use crate::engine::fakes::FakeChat;

fn id(s: &str) -> OwnedUserId {
    UserId::parse(s).unwrap()
}

fn t0() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000)
}

fn person(name: &str, groups: &[&str]) -> Person {
    Person {
        id: format!("id-{name}"),
        username: name.into(),
        name: format!("{name} (shown name)"),
        email: None,
        active: true,
        groups: groups.iter().map(|g| (*g).to_owned()).collect(),
        stay_until: None,
        matrix: Matrix {
            house: id(&format!("@{name}:house.org")),
            linked: Vec::new(),
            preferred: None,
        },
    }
}

/// A write: (person id, linked, preferred).
type Write = (String, Vec<OwnedUserId>, Option<OwnedUserId>);

/// The house directory: people, and what a write does to them.
struct FakeDirectory {
    people: StdMutex<Vec<Person>>,
    writes: StdMutex<Vec<Write>>,
    down: StdMutex<bool>,
}

impl FakeDirectory {
    fn new(people: Vec<Person>) -> Self {
        Self {
            people: StdMutex::new(people),
            writes: StdMutex::default(),
            down: StdMutex::new(false),
        }
    }

    fn linked(&self, username: &str) -> (Vec<String>, Option<String>) {
        let people = self.people.lock().unwrap();
        let p = people.iter().find(|p| p.username == username).unwrap();
        (
            p.matrix.linked.iter().map(ToString::to_string).collect(),
            p.matrix.preferred.as_ref().map(ToString::to_string),
        )
    }
}

impl Links for FakeDirectory {
    async fn snapshot(&self) -> Result<Snapshot> {
        if *self.down.lock().unwrap() {
            anyhow::bail!("connection refused");
        }
        Ok(Snapshot {
            people: People::new(self.people.lock().unwrap().clone()),
            groups: ["residents".to_owned()].into(),
            generated_at: t0(),
        })
    }

    async fn set_matrix(
        &self,
        person: &str,
        linked: &[OwnedUserId],
        preferred: Option<&UserId>,
    ) -> Result<Written> {
        if *self.down.lock().unwrap() {
            anyhow::bail!("connection refused");
        }
        self.writes.lock().unwrap().push((
            person.to_owned(),
            linked.to_vec(),
            preferred.map(ToOwned::to_owned),
        ));
        let mut people = self.people.lock().unwrap();
        let taken = linked.iter().any(|a| {
            a.server_name().as_str() == "house.org"
                || people
                    .iter()
                    .any(|p| p.id != person && p.matrix.linked.contains(a))
        });
        if taken {
            return Ok(Written::Conflict);
        }
        if preferred.is_some_and(|p| !linked.iter().any(|a| a == p)) {
            return Ok(Written::PreferredNotLinked);
        }
        let Some(p) = people.iter_mut().find(|p| p.id == person) else {
            return Ok(Written::UnknownPerson);
        };
        p.matrix.linked = linked.to_vec();
        p.matrix.preferred = preferred.map(ToOwned::to_owned);
        Ok(Written::Done)
    }
}

struct Bench {
    desk: LinkDesk,
    dir: FakeDirectory,
    chat: FakeChat,
}

impl Bench {
    fn new() -> Self {
        Self {
            desk: LinkDesk::new(["residents".to_owned()].into()),
            dir: FakeDirectory::new(vec![
                person("anna", &["residents"]),
                person("ben", &["residents"]),
                person("guest", &["guests"]),
            ]),
            chat: FakeChat::default(),
        }
    }

    async fn say(&self, from: &str, body: &str, at: SystemTime) -> String {
        self.answer(from, body, true, false, at).await
    }

    async fn answer(
        &self,
        from: &str,
        body: &str,
        direct: bool,
        admin: bool,
        at: SystemTime,
    ) -> String {
        self.desk
            .answer(&self.dir, &self.chat, &id(from), body, direct, admin, at)
            .await
            .expect("a !link answer")
    }

    /// (account, text) of every message the bot wrote to someone.
    fn dms(&self) -> Vec<(String, String)> {
        self.chat
            .dms
            .lock()
            .unwrap()
            .iter()
            .map(|(a, t, _)| (a.clone(), t.clone()))
            .collect()
    }
}

#[test]
fn the_commands() {
    let p = |b: &str| parse(b).unwrap();
    assert_eq!(parse("hello"), None);
    assert_eq!(parse("!linked"), None);
    assert_eq!(p("!link"), Ask::Show);
    assert_eq!(p("!LINK help"), Ask::Show);
    assert_eq!(
        p("!link @anna:matrix.org"),
        Ask::Start(id("@anna:matrix.org"))
    );
    assert_eq!(p("!link confirm Anna"), Ask::Confirm("anna".into()));
    assert_eq!(p("!link decline anna"), Ask::Decline("anna".into()));
    assert_eq!(p("!link cancel"), Ask::Cancel);
    assert_eq!(p("!link remove @a:x.org"), Ask::Remove(id("@a:x.org")));
    assert_eq!(p("!link prefer"), Ask::Prefer(Target::This));
    assert_eq!(p("!link prefer house"), Ask::Prefer(Target::House));
    assert_eq!(
        p("!link prefer @a:x.org"),
        Ask::Prefer(Target::Account(id("@a:x.org")))
    );
    assert_eq!(
        p("!link set anna @a:x.org"),
        Ask::Set("anna".into(), id("@a:x.org"))
    );
    assert_eq!(
        p("!link unset anna @a:x.org"),
        Ask::Unset("anna".into(), id("@a:x.org"))
    );
    assert_eq!(
        p("!link prefer anna house"),
        Ask::PreferFor("anna".into(), Target::House)
    );
    // the old code request, and anything else: how it works now
    for odd in [
        "!link anna",
        "!link @not an id",
        "!link confirm",
        "!link remove anna",
        "!link a b c d",
    ] {
        assert_eq!(p(odd), Ask::Usage, "{odd}");
    }
}

#[tokio::test]
async fn a_link_is_asked_from_the_house_account_and_confirmed_by_the_other_one() {
    let b = Bench::new();
    let a = b
        .say("@anna:house.org", "!link @anna:matrix.org", t0())
        .await;
    assert!(a.contains("!link confirm anna"), "{a}");
    // the external account is asked, naming only the username
    let dms = b.dms();
    assert_eq!(dms.len(), 1);
    assert_eq!(dms[0].0, "@anna:matrix.org");
    assert!(dms[0].1.contains("`!link confirm anna`"), "{}", dms[0].1);
    assert!(!dms[0].1.contains("shown name"), "{}", dms[0].1);
    // nothing is written before the confirmation
    assert!(b.dir.writes.lock().unwrap().is_empty());
    let later = t0() + Duration::from_secs(600);
    let a = b.say("@anna:matrix.org", "!link confirm anna", later).await;
    assert!(a.starts_with('✅') && a.contains("!link prefer"), "{a}");
    assert_eq!(
        b.dir.linked("anna"),
        (vec!["@anna:matrix.org".into()], None)
    );
    // the house account hears of it
    assert!(b
        .dms()
        .iter()
        .any(|(to, t)| to == "@anna:house.org" && t.contains("bestätigt")));
    // from the linked account: prefer it, and back to the house account
    let a = b.say("@anna:matrix.org", "!link prefer", later).await;
    assert!(a.starts_with('✅'), "{a}");
    assert_eq!(
        b.dir.linked("anna"),
        (
            vec!["@anna:matrix.org".into()],
            Some("@anna:matrix.org".into())
        )
    );
    let a = b.say("@anna:matrix.org", "!link", later).await;
    assert!(
        a.contains("@anna:matrix.org") && a.contains("@anna:house.org"),
        "{a}"
    );
    b.say("@anna:house.org", "!link prefer house", later).await;
    assert_eq!(b.dir.linked("anna").1, None);
    // removing the preferred link prefers the house account again
    b.say("@anna:matrix.org", "!link prefer", later).await;
    let a = b
        .say("@anna:house.org", "!link remove @anna:matrix.org", later)
        .await;
    assert!(a.starts_with('✅'), "{a}");
    assert_eq!(b.dir.linked("anna"), (vec![], None));
}

#[tokio::test]
async fn only_the_external_account_itself_confirms_in_time_and_in_private() {
    let b = Bench::new();
    b.say("@anna:house.org", "!link @anna:matrix.org", t0())
        .await;
    let soon = t0() + Duration::from_secs(60);
    // another account, the house account, another username: no
    for (from, body) in [
        ("@mallory:matrix.org", "!link confirm anna"),
        ("@anna:house.org", "!link confirm anna"),
        ("@anna:matrix.org", "!link confirm ben"),
    ] {
        let a = b.say(from, body, soon).await;
        assert!(a.contains("keine offene Anfrage"), "{from}: {a}");
    }
    // not in a private chat: nothing happens at all
    let a = b
        .answer("@anna:matrix.org", "!link confirm anna", false, false, soon)
        .await;
    assert!(a.contains("Direktchat"), "{a}");
    assert!(b.dir.writes.lock().unwrap().is_empty());
    // too late
    let late = t0() + EXPIRY;
    let a = b.say("@anna:matrix.org", "!link confirm anna", late).await;
    assert!(a.contains("keine offene Anfrage"), "{a}");
    assert!(b.dir.writes.lock().unwrap().is_empty());
}

#[tokio::test]
async fn one_open_request_per_person_and_a_decline_holds_for_a_day() {
    let b = Bench::new();
    b.say("@anna:house.org", "!link @anna:matrix.org", t0())
        .await;
    // the same again: not asked twice
    let a = b
        .say("@anna:house.org", "!link @anna:matrix.org", t0())
        .await;
    assert!(a.contains("schon gefragt"), "{a}");
    assert_eq!(b.dms().len(), 1);
    // another account replaces the request: the first can no longer confirm
    b.say("@anna:house.org", "!link @anna:example.org", t0())
        .await;
    let a = b.say("@anna:matrix.org", "!link confirm anna", t0()).await;
    assert!(a.contains("keine offene Anfrage"), "{a}");
    // declined: the house account hears of it, and that account is not asked again today
    let a = b.say("@anna:example.org", "!link decline anna", t0()).await;
    assert!(a.contains("nicht mit anna verknüpft"), "{a}");
    assert!(b
        .dms()
        .iter()
        .any(|(to, t)| to == "@anna:house.org" && t.contains("abgelehnt")));
    let a = b
        .say("@anna:house.org", "!link @anna:example.org", t0())
        .await;
    assert!(a.contains("abgelehnt"), "{a}");
    let a = b.say("@anna:house.org", "!link cancel", t0()).await;
    assert!(a.contains("keine offene Anfrage"), "{a}");
    assert!(b.dir.writes.lock().unwrap().is_empty());
}

#[tokio::test]
async fn who_may_start_and_what_may_be_linked() {
    let b = Bench::new();
    b.dir.people.lock().unwrap()[1].matrix.linked = vec![id("@ben:matrix.org")];
    let start = |from: &'static str, account: &'static str| {
        let b = &b;
        async move { b.say(from, &format!("!link {account}"), t0()).await }
    };
    // not from the house account: an unknown account, or a linked one
    assert!(start("@anna:matrix.org", "@anna:example.org")
        .await
        .contains("Hauskonto"));
    assert!(start("@ben:matrix.org", "@ben:example.org")
        .await
        .contains("Hauskonto"));
    // a guest, an inactive person: not theirs to link
    assert!(start("@guest:house.org", "@guest:matrix.org")
        .await
        .contains("wohnt"));
    b.dir.people.lock().unwrap()[0].active = false;
    assert!(start("@anna:house.org", "@anna:matrix.org")
        .await
        .contains("Hauskonto"));
    b.dir.people.lock().unwrap()[0].active = true;
    // the house's server, another person's link or house account, one linked already
    assert!(start("@anna:house.org", "@other:house.org")
        .await
        .contains("Server des Hauses"));
    assert!(start("@anna:house.org", "@ben:matrix.org")
        .await
        .contains("jemand anderem"));
    b.dir.people.lock().unwrap()[0].matrix.linked = vec![id("@anna:matrix.org")];
    assert!(start("@anna:house.org", "@anna:matrix.org")
        .await
        .contains("schon mit deinem"));
    // the most links there may be
    b.dir.people.lock().unwrap()[0].matrix.linked = (0..MAX_LINKED)
        .map(|i| id(&format!("@a{i}:matrix.org")))
        .collect();
    assert!(start("@anna:house.org", "@new:matrix.org")
        .await
        .contains("so viele"));
    // nobody was asked, nothing was written
    assert!(b.dms().is_empty());
    assert!(b.dir.writes.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_account_taken_meanwhile_is_refused_at_the_confirmation() {
    let b = Bench::new();
    b.say("@anna:house.org", "!link @shared:matrix.org", t0())
        .await;
    // ben links it in between (an admin)
    let a = b
        .answer(
            "@admin:house.org",
            "!link set ben @shared:matrix.org",
            true,
            true,
            t0(),
        )
        .await;
    assert!(a.starts_with('✅'), "{a}");
    let a = b
        .say("@shared:matrix.org", "!link confirm anna", t0())
        .await;
    assert!(a.contains("jemand anderem"), "{a}");
    assert_eq!(b.dir.linked("anna").0, Vec::<String>::new());
    // and the directory refuses it even when the bot did not know (409)
    let c = Bench::new();
    c.say("@anna:house.org", "!link @shared:matrix.org", t0())
        .await;
    c.dir.people.lock().unwrap()[1].matrix.linked = vec![id("@shared:matrix.org")];
    c.dir.people.lock().unwrap()[1].active = false;
    let a = c
        .say("@shared:matrix.org", "!link confirm anna", t0())
        .await;
    assert!(a.contains("jemand anderem"), "{a}");
}

#[tokio::test]
async fn requests_are_limited_per_person_per_account_and_in_all() {
    let b = Bench::new();
    // per external account, whoever asks: three a day
    for (who, at) in [("anna", 0), ("ben", 1), ("anna", 2)] {
        b.desk.inner.lock().await.pending.clear();
        let a = b
            .say(
                &format!("@{who}:house.org"),
                "!link @target:matrix.org",
                t0() + Duration::from_secs(at),
            )
            .await;
        assert!(a.contains("📨"), "{a}");
    }
    let a = b
        .say("@ben:house.org", "!link @target:matrix.org", t0())
        .await;
    assert!(a.contains("zu viele"), "{a}");
    // per person: five a day
    let c = Bench::new();
    for i in 0..PER_PERSON_PER_DAY {
        let a = c
            .say("@anna:house.org", &format!("!link @a{i}:matrix.org"), t0())
            .await;
        assert!(a.contains("📨"), "{a}");
    }
    let a = c.say("@anna:house.org", "!link @a9:matrix.org", t0()).await;
    assert!(a.contains("zu viele"), "{a}");
    // a day later again
    let a = c
        .say("@anna:house.org", "!link @a9:matrix.org", t0() + DAY)
        .await;
    assert!(a.contains("📨"), "{a}");
    // in all: thirty an hour
    let d = Bench::new();
    let mut inner = d.desk.inner.lock().await;
    for i in 0..PER_HOUR {
        inner
            .started
            .push((format!("p{i}"), id(&format!("@x{i}:matrix.org")), t0()));
    }
    drop(inner);
    let a = d
        .say("@anna:house.org", "!link @anna:matrix.org", t0())
        .await;
    assert!(a.contains("zu viele"), "{a}");
}

#[tokio::test]
async fn admins_set_and_unset_links_and_people_cannot() {
    let b = Bench::new();
    let admin = |body: &'static str| {
        let b = &b;
        async move { b.answer("@admin:house.org", body, true, true, t0()).await }
    };
    // not for people, even with the right words
    let a = b
        .say("@anna:house.org", "!link set anna @anna:matrix.org", t0())
        .await;
    assert!(a.contains("Matrix-Konten verknüpfen"), "{a}");
    assert!(admin("!link set anna @anna:matrix.org")
        .await
        .starts_with('✅'));
    assert!(admin("!link prefer anna @anna:matrix.org")
        .await
        .starts_with('✅'));
    assert_eq!(
        b.dir.linked("anna"),
        (
            vec!["@anna:matrix.org".into()],
            Some("@anna:matrix.org".into())
        )
    );
    assert!(admin("!link set nobody @x:matrix.org")
        .await
        .contains("No active person"));
    assert!(admin("!link set ben @anna:matrix.org")
        .await
        .contains("someone else"));
    assert!(admin("!link set ben @x:house.org")
        .await
        .contains("house's server"));
    assert!(admin("!link prefer ben @x:matrix.org")
        .await
        .contains("not linked"));
    // unlinking the preferred one: the house account again
    assert!(admin("!link unset anna @anna:matrix.org")
        .await
        .starts_with('✅'));
    assert_eq!(b.dir.linked("anna"), (vec![], None));
    assert!(b.dms().is_empty(), "an admin's link asks nobody");
}

#[tokio::test]
async fn the_bot_s_own_last_write_counts_until_the_snapshot_shows_it() {
    let b = Bench::new();
    b.desk
        .answer(
            &b.dir,
            &b.chat,
            &id("@admin:house.org"),
            "!link set anna @a1:matrix.org",
            true,
            true,
            t0(),
        )
        .await;
    // a directory whose snapshot lags behind its writes
    b.dir.people.lock().unwrap()[0].matrix.linked.clear();
    b.desk
        .answer(
            &b.dir,
            &b.chat,
            &id("@admin:house.org"),
            "!link set anna @a2:matrix.org",
            true,
            true,
            t0(),
        )
        .await;
    let writes = b.dir.writes.lock().unwrap();
    assert_eq!(
        writes.last().unwrap().1,
        [id("@a1:matrix.org"), id("@a2:matrix.org")],
        "the first link is not lost"
    );
}

#[tokio::test]
async fn a_directory_that_is_down_changes_nothing() {
    let b = Bench::new();
    b.say("@anna:house.org", "!link @anna:matrix.org", t0())
        .await;
    *b.dir.down.lock().unwrap() = true;
    let a = b.say("@anna:matrix.org", "!link confirm anna", t0()).await;
    assert!(a.contains("nicht lesen"), "{a}");
    *b.dir.down.lock().unwrap() = false;
    // the request is still open
    let a = b.say("@anna:matrix.org", "!link confirm anna", t0()).await;
    assert!(a.starts_with('✅'), "{a}");
    // an account the bot cannot reach: no request
    let c = Bench::new();
    c.chat
        .unknown
        .lock()
        .unwrap()
        .push("@gone:matrix.org".into());
    let a = c
        .say("@anna:house.org", "!link @gone:matrix.org", t0())
        .await;
    assert!(a.contains("nicht erreichen"), "{a}");
    let a = c.say("@gone:matrix.org", "!link confirm anna", t0()).await;
    assert!(a.contains("keine offene Anfrage"), "{a}");
}
