//! Linking Matrix accounts on other servers to a person, inside Matrix (house-infra
//! identity-review PLAN.md D-9). The links live in the house directory; this bot is the only
//! one that writes them (`PUT /v1/people/{id}/matrix`, [`Links::set_matrix`]).
//!
//! * A person writes `!link @them:other.server` to the bot from their **house account**: the
//!   homeserver vouches for the sender, and the house account's localpart is their username,
//!   which names them in the directory's snapshot. Only active people in the groups whose
//!   rooms the bot manages may link (not a guest, not a former resident).
//! * The bot opens a private chat with that account and asks it to confirm with
//!   `!link confirm <username>` (or refuse with `!link decline <username>`) within
//!   [`EXPIRY`]. The confirmation counts only from that account itself, in its private chat
//!   with the bot; then the bot writes the person's links and tells the house account.
//! * `!link remove @x`, `!link prefer @x|house` (from the house account or a linked one;
//!   `!link prefer` alone: the account it is written from), `!link cancel`, `!link` (what is
//!   linked). Admins, in their admin chat: `!link set <username> @x`, `!link unset <username>
//!   @x`, `!link prefer <username> @x|house`, without a confirmation.
//!
//! Guards: one open request per person (a new one replaces it), a request expires after
//! [`EXPIRY`]; at most [`PER_PERSON_PER_DAY`] requests per person, [`PER_ACCOUNT_PER_DAY`]
//! per external account whoever asks, [`PER_HOUR`] in all; an account declined is not asked
//! again by the same person for a day; an account on the house's server, one already linked to
//! someone else (the directory refuses it too: 409) and more than [`MAX_LINKED`] links are
//! refused; everything only in a private chat with the bot. What the bot writes to an external
//! account names only the asking username, never a name people edit themselves. Requests are
//! kept in memory: a restart forgets them (the person asks again).
//!
//! People hear German (what the house speaks), admins English.

use std::{
    collections::{BTreeSet, HashMap},
    time::{Duration, SystemTime},
};

use anyhow::Result;
use mxbot_common::{
    directory::{Directory, People, Person, Snapshot, Written},
    matrix_sdk::ruma::{OwnedUserId, UserId},
};
use tokio::sync::Mutex;
use tracing::{info, warn};

use crate::engine::{AskAgain, Chat};

/// The answer to `!link` anywhere but in the sender's private chat with the bot.
pub const ELSEWHERE: &str = "🔒 `!link` bitte nur in einem Direktchat mit mir.";

/// How long a request waits for the external account's confirmation.
pub const EXPIRY: Duration = Duration::from_secs(30 * 60);

/// Requests one person starts per 24 hours.
pub const PER_PERSON_PER_DAY: usize = 5;

/// Requests to confirm one external account gets per 24 hours, whoever asks.
pub const PER_ACCOUNT_PER_DAY: usize = 3;

/// Requests to confirm in all per hour.
pub const PER_HOUR: usize = 30;

/// Linked accounts one person may have.
pub const MAX_LINKED: usize = 10;

const DAY: Duration = Duration::from_secs(24 * 3600);
const HOUR: Duration = Duration::from_secs(3600);

/// How long the bot trusts its own last write over the snapshot (which may not show it yet).
const KEEP_WRITTEN: Duration = Duration::from_secs(3600);

/// The directory as linking needs it (the house directory; a fake in the tests).
#[allow(async_fn_in_trait)]
pub trait Links {
    async fn snapshot(&self) -> Result<Snapshot>;
    async fn set_matrix(
        &self,
        person: &str,
        linked: &[OwnedUserId],
        preferred: Option<&UserId>,
    ) -> Result<Written>;
}

impl Links for Directory {
    async fn snapshot(&self) -> Result<Snapshot> {
        Directory::snapshot(self).await
    }

    async fn set_matrix(
        &self,
        person: &str,
        linked: &[OwnedUserId],
        preferred: Option<&UserId>,
    ) -> Result<Written> {
        Directory::set_matrix(self, person, linked, preferred).await
    }
}

/// Which account `!link prefer` names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// The account the command is written from.
    This,
    House,
    Account(OwnedUserId),
}

/// A `!link` command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    Show,
    Start(OwnedUserId),
    Confirm(String),
    Decline(String),
    Cancel,
    Remove(OwnedUserId),
    Prefer(Target),
    /// Admins only.
    Set(String, OwnedUserId),
    Unset(String, OwnedUserId),
    PreferFor(String, Target),
    Usage,
}

/// `body` as a `!link` command; None when it is none.
pub fn parse(body: &str) -> Option<Ask> {
    let mut words = body.split_whitespace();
    if !words.next()?.eq_ignore_ascii_case("!link") {
        return None;
    }
    let args: Vec<&str> = words.collect();
    let id = |s: &str| UserId::parse(s).ok();
    let name = |s: &str| s.to_lowercase();
    let target = |s: &str| {
        if s.eq_ignore_ascii_case("house") {
            Some(Target::House)
        } else {
            id(s).map(Target::Account)
        }
    };
    let lower: Vec<String> = args.iter().map(|a| a.to_lowercase()).collect();
    let verb = lower.first().map(String::as_str);
    Some(match (verb, args.as_slice()) {
        (None | Some("help"), [] | [_]) => Ask::Show,
        (Some(_), [a]) if a.starts_with('@') => id(a).map_or(Ask::Usage, Ask::Start),
        (Some("confirm"), [_, u]) => Ask::Confirm(name(u)),
        (Some("decline"), [_, u]) => Ask::Decline(name(u)),
        (Some("cancel"), [_]) => Ask::Cancel,
        (Some("remove"), [_, a]) => id(a).map_or(Ask::Usage, Ask::Remove),
        (Some("prefer"), [_]) => Ask::Prefer(Target::This),
        (Some("prefer"), [_, t]) => target(t).map_or(Ask::Usage, Ask::Prefer),
        (Some("prefer"), [_, u, t]) => target(t).map_or(Ask::Usage, |t| Ask::PreferFor(name(u), t)),
        (Some("set"), [_, u, a]) => id(a).map_or(Ask::Usage, |a| Ask::Set(name(u), a)),
        (Some("unset"), [_, u, a]) => id(a).map_or(Ask::Usage, |a| Ask::Unset(name(u), a)),
        _ => Ask::Usage,
    })
}

/// A request waiting for the external account.
#[derive(Clone, Debug)]
struct Pending {
    account: OwnedUserId,
    at: SystemTime,
}

#[derive(Default)]
struct Inner {
    /// By username: one per person.
    pending: HashMap<String, Pending>,
    /// Requests started (username, account, when), the last day: the limits.
    started: Vec<(String, OwnedUserId, SystemTime)>,
    /// (username, account) → when the account declined.
    declined: HashMap<(String, OwnedUserId), SystemTime>,
    /// By username: the links the bot wrote last, and when.
    written: HashMap<String, (Vec<OwnedUserId>, Option<OwnedUserId>, SystemTime)>,
}

impl Inner {
    fn tidy(&mut self, now: SystemTime) {
        let age = |at: SystemTime| now.duration_since(at).unwrap_or_default();
        self.pending.retain(|_, p| age(p.at) < EXPIRY);
        self.started.retain(|(_, _, at)| age(*at) < DAY);
        self.declined.retain(|_, at| age(*at) < DAY);
        self.written.retain(|_, (_, _, at)| age(*at) < KEEP_WRITTEN);
    }

    /// The person's links and preference: the bot's own last write while it is recent (the
    /// snapshot may not show it yet), else the snapshot's.
    fn links(&self, person: &Person) -> (Vec<OwnedUserId>, Option<OwnedUserId>) {
        match self.written.get(&person.username) {
            Some((linked, preferred, _)) => (linked.clone(), preferred.clone()),
            None => (
                person.matrix.linked.clone(),
                person.matrix.preferred.clone(),
            ),
        }
    }

    /// Whether `account` is linked to anyone but `person` (inactive people too: the directory
    /// refuses it all the same).
    fn linked_elsewhere(&self, people: &People, person: &Person, account: &UserId) -> bool {
        people
            .all()
            .iter()
            .filter(|p| p.username != person.username)
            .any(|p| p.matrix.house == account || self.links(p).0.iter().any(|a| a == account))
    }

    /// Why `username` may not start a request for `account` now, if they may not.
    fn limited(&self, username: &str, account: &UserId, now: SystemTime) -> Option<&'static str> {
        let age = |at: SystemTime| now.duration_since(at).unwrap_or_default();
        if self
            .declined
            .contains_key(&(username.to_owned(), account.to_owned()))
        {
            return Some("declined");
        }
        if self
            .started
            .iter()
            .filter(|(u, _, _)| u == username)
            .count()
            >= PER_PERSON_PER_DAY
        {
            return Some("person");
        }
        if self.started.iter().filter(|(_, a, _)| a == account).count() >= PER_ACCOUNT_PER_DAY {
            return Some("account");
        }
        if self
            .started
            .iter()
            .filter(|(_, _, at)| age(*at) < HOUR)
            .count()
            >= PER_HOUR
        {
            return Some("all");
        }
        None
    }
}

/// The desk: open requests and the limits, shared by every `!link`. One command at a time (a
/// read of the directory and a write in between are one step).
pub struct LinkDesk {
    /// The groups whose people may link (the groups the bot's rooms follow).
    groups: BTreeSet<String>,
    inner: Mutex<Inner>,
}

/// The person `sender` is: whose house account it is, or (with `linked`) whose link.
fn person_of<'a>(people: &'a People, sender: &UserId, linked: bool) -> Option<&'a Person> {
    people
        .active()
        .find(|p| p.matrix.house == sender)
        .or_else(|| linked.then(|| people.owner_of(sender)).flatten())
}

impl LinkDesk {
    pub fn new(groups: BTreeSet<String>) -> Self {
        Self {
            groups,
            inner: Mutex::new(Inner::default()),
        }
    }

    fn may_link(&self, person: &Person) -> bool {
        person.groups.iter().any(|g| self.groups.contains(g))
    }

    /// The answer to `body` from `sender`, when it is `!link`. `direct`: the room is the
    /// private chat of the bot and `sender`; `admin`: it is an admin's console. The bot writes
    /// to the other accounts a request concerns through `chat`.
    #[allow(clippy::too_many_arguments)]
    pub async fn answer(
        &self,
        dir: &impl Links,
        chat: &impl Chat,
        sender: &UserId,
        body: &str,
        direct: bool,
        admin: bool,
        now: SystemTime,
    ) -> Option<String> {
        let ask = parse(body)?;
        if !direct {
            return Some(ELSEWHERE.to_owned());
        }
        let admin_only = matches!(ask, Ask::Set(..) | Ask::Unset(..) | Ask::PreferFor(..));
        if admin_only && !admin {
            return Some(usage());
        }
        if matches!(ask, Ask::Usage) {
            return Some(usage());
        }
        let mut inner = self.inner.lock().await;
        inner.tidy(now);
        let snapshot = match dir.snapshot().await {
            Ok(s) => s,
            Err(e) => {
                warn!("!link: the directory: {e:#}");
                return Some(if admin_only {
                    format!("⚠️ The directory cannot be read now: {e:#}")
                } else {
                    "⚠️ Ich kann das Verzeichnis des Hauses gerade nicht lesen. Bitte versuch es \
                     später noch einmal."
                        .to_owned()
                });
            }
        };
        let people = &snapshot.people;
        let this = person_of(people, sender, true);
        Some(match ask {
            Ask::Show => self.show(&inner, people, sender),
            Ask::Start(account) => {
                self.start(&mut inner, chat, people, sender, account, now)
                    .await
            }
            Ask::Confirm(username) => {
                confirm(&mut inner, dir, chat, people, sender, &username, now).await
            }
            Ask::Decline(username) => {
                decline(&mut inner, chat, people, sender, &username, now).await
            }
            Ask::Cancel => match person_of(people, sender, false) {
                Some(p) if inner.pending.remove(&p.username).is_some() => {
                    "Die offene Anfrage ist zurückgenommen.".to_owned()
                }
                _ => "Es gibt keine offene Anfrage.".to_owned(),
            },
            Ask::Remove(account) => {
                let Some(person) = this.filter(|p| self.may_link(p)) else {
                    return Some(not_yours());
                };
                let (mut linked, mut preferred) = inner.links(person);
                if !linked.contains(&account) {
                    return Some(format!("{account} ist nicht mit deinem Konto verknüpft."));
                }
                linked.retain(|a| *a != account);
                if preferred.as_ref() == Some(&account) {
                    preferred = None;
                }
                let done = format!("✅ {account} ist nicht mehr mit deinem Konto verknüpft.");
                write(&mut inner, dir, person, linked, preferred, now, done, false).await
            }
            Ask::Prefer(target) => {
                let Some(person) = this.filter(|p| self.may_link(p)) else {
                    return Some(not_yours());
                };
                let target = match target {
                    Target::This => Some(sender.to_owned()),
                    Target::House => None,
                    Target::Account(a) => Some(a),
                };
                prefer(&mut inner, dir, person, target, now, false).await
            }
            Ask::Set(username, account) => {
                let Some(person) = people.by_username(&username).filter(|p| p.active) else {
                    return Some(format!("No active person {username} in the directory."));
                };
                if let Some(why) = refuse_link(&inner, people, person, &account) {
                    return Some(format!("Not linked: {why}."));
                }
                let (mut linked, preferred) = inner.links(person);
                if linked.contains(&account) {
                    return Some(format!("{account} is linked to {username} already."));
                }
                linked.push(account.clone());
                info!(%username, %account, admin = %sender, "!link: an admin links an account");
                let done = format!("✅ {account} is linked to {username}.");
                write(&mut inner, dir, person, linked, preferred, now, done, true).await
            }
            Ask::Unset(username, account) => {
                let Some(person) = people.by_username(&username) else {
                    return Some(format!("No person {username} in the directory."));
                };
                let (mut linked, mut preferred) = inner.links(person);
                if !linked.contains(&account) {
                    return Some(format!("{account} is not linked to {username}."));
                }
                linked.retain(|a| *a != account);
                if preferred.as_ref() == Some(&account) {
                    preferred = None;
                }
                info!(%username, %account, admin = %sender, "!link: an admin unlinks an account");
                let done = format!("✅ {account} is no longer linked to {username}.");
                write(&mut inner, dir, person, linked, preferred, now, done, true).await
            }
            Ask::PreferFor(username, target) => {
                let Some(person) = people.by_username(&username).filter(|p| p.active) else {
                    return Some(format!("No active person {username} in the directory."));
                };
                let target = match target {
                    Target::Account(a) => Some(a),
                    Target::House | Target::This => None,
                };
                prefer(&mut inner, dir, person, target, now, true).await
            }
            Ask::Usage => usage(),
        })
    }

    fn show(&self, inner: &Inner, people: &People, sender: &UserId) -> String {
        let Some(person) = person_of(people, sender, true).filter(|p| self.may_link(p)) else {
            return format!("{}\n\n{}", not_yours(), usage());
        };
        let (linked, preferred) = inner.links(person);
        let list = if linked.is_empty() {
            "keine".to_owned()
        } else {
            linked
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        };
        let address = preferred.as_ref().unwrap_or(&person.matrix.house);
        let pending = inner
            .pending
            .get(&person.username)
            .map_or(String::new(), |p| {
                format!(
                    "\nOffene Anfrage: {} (wartet auf `!link confirm {}` von dort).",
                    p.account, person.username
                )
            });
        format!(
            "🔗 Dein Hauskonto: {house}\nVerknüpfte Konten: {list}\nDort lade ich dich ein und \
             schreibe dir: {address}{pending}\n\n{usage}",
            house = person.matrix.house,
            usage = usage(),
        )
    }

    async fn start(
        &self,
        inner: &mut Inner,
        chat: &impl Chat,
        people: &People,
        sender: &UserId,
        account: OwnedUserId,
        now: SystemTime,
    ) -> String {
        let Some(person) = person_of(people, sender, false) else {
            return "🏠 Neue Konten verknüpfst du von deinem Hauskonto aus (dem Matrix-Konto auf \
                    dem Server des Hauses): schreib mir `!link @konto:server` von dort."
                .to_owned();
        };
        if !self.may_link(person) {
            return not_yours();
        }
        if let Some(why) = refuse_link(inner, people, person, &account) {
            return format!("❌ {account} kann nicht verknüpft werden: {}.", german(why));
        }
        let (linked, _) = inner.links(person);
        if linked.contains(&account) {
            return format!("{account} ist schon mit deinem Konto verknüpft.");
        }
        if let Some(p) = inner.pending.get(&person.username) {
            if p.account == account {
                return format!(
                    "⏳ Ich habe {account} schon gefragt: bestätige von dort mit `!link confirm \
                     {}`.",
                    person.username
                );
            }
        }
        if let Some(why) = inner.limited(&person.username, &account, now) {
            info!(person = %person.username, %account, why, "!link: a request over its limit");
            return match why {
                "declined" => format!(
                    "❌ {account} hat deine Anfrage abgelehnt. Frag morgen noch einmal, wenn es \
                     ein Versehen war."
                ),
                _ => "⏳ Gerade sind zu viele Anfragen offen oder gestellt. Bitte versuch es \
                      morgen noch einmal."
                    .to_owned(),
            };
        }
        let at_secs = now
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let key = format!("link-ask:{}:{account}:{at_secs}", person.username);
        inner
            .started
            .push((person.username.clone(), account.clone(), now));
        match chat
            .message_person(&account, &question(&person.username, &account), &key)
            .await
        {
            Ok(()) => {
                info!(person = %person.username, %account, "!link: asked the account to confirm");
                inner.pending.insert(
                    person.username.clone(),
                    Pending {
                        account: account.clone(),
                        at: now,
                    },
                );
                format!(
                    "📨 Ich habe {account} eine Nachricht geschickt (eine Einladung in einen \
                     Direktchat mit mir). Nimm sie dort an und antworte innerhalb von 30 Minuten \
                     mit `!link confirm {}`.",
                    person.username
                )
            }
            Err(e) if e.is::<AskAgain>() => {
                "⏳ Ich kann den Chat mit diesem Konto gerade nicht prüfen. Bitte versuch es \
                 gleich noch einmal."
                    .to_owned()
            }
            Err(e) => {
                warn!(person = %person.username, %account, "!link: asking the account failed: {e:#}");
                format!(
                    "❌ Ich konnte {account} nicht erreichen. Stimmt die Matrix-ID, und nimmt \
                     der Server Einladungen von hier an?"
                )
            }
        }
    }
}

/// Why `account` cannot be linked to `person`, if it cannot.
fn refuse_link(
    inner: &Inner,
    people: &People,
    person: &Person,
    account: &UserId,
) -> Option<&'static str> {
    if account.server_name() == person.matrix.house.server_name() {
        return Some("it is on the house's server");
    }
    if inner.linked_elsewhere(people, person, account) {
        return Some("it is linked to someone else");
    }
    if inner.links(person).0.len() >= MAX_LINKED {
        return Some("the person has the most links there may be");
    }
    None
}

fn german(why: &str) -> &'static str {
    match why {
        "it is on the house's server" => "es ist ein Konto auf dem Server des Hauses",
        "it is linked to someone else" => "es ist schon mit jemand anderem verknüpft",
        _ => "du hast schon so viele verknüpfte Konten, wie es geben darf",
    }
}

/// `!link confirm <username>` from the external account.
async fn confirm(
    inner: &mut Inner,
    dir: &impl Links,
    chat: &impl Chat,
    people: &People,
    sender: &UserId,
    username: &str,
    now: SystemTime,
) -> String {
    let open = inner
        .pending
        .get(username)
        .filter(|p| p.account == sender)
        .cloned();
    let Some(request) = open else {
        return format!(
            "Es gibt keine offene Anfrage von {username} für dieses Konto (eine Anfrage gilt 30 \
             Minuten)."
        );
    };
    let Some(person) = people.by_username(username).filter(|p| p.active) else {
        inner.pending.remove(username);
        return "❌ Diese Person gibt es im Verzeichnis nicht mehr.".to_owned();
    };
    if let Some(why) = refuse_link(inner, people, person, sender) {
        inner.pending.remove(username);
        return format!(
            "❌ Dieses Konto kann nicht verknüpft werden: {}.",
            german(why)
        );
    }
    let (mut linked, preferred) = inner.links(person);
    if !linked.contains(&request.account) {
        linked.push(request.account.clone());
    }
    let done = format!(
        "✅ Dieses Konto ({sender}) ist jetzt mit {username} verknüpft. Soll ich dich künftig \
         hier einladen und anschreiben? Dann schreib hier `!link prefer`."
    );
    let answer = write(inner, dir, person, linked, preferred, now, done, false).await;
    if answer.starts_with('✅') {
        inner.pending.remove(username);
        let key = format!("link-done:{username}:{sender}:{}", secs(request.at));
        let text = format!("✅ {sender} hat bestätigt und ist jetzt mit deinem Konto verknüpft.");
        if let Err(e) = chat.message_person(&person.matrix.house, &text, &key).await {
            info!(person = %username, "!link: telling the house account failed: {e:#}");
        }
    }
    answer
}

/// `!link decline <username>` from the external account.
async fn decline(
    inner: &mut Inner,
    chat: &impl Chat,
    people: &People,
    sender: &UserId,
    username: &str,
    now: SystemTime,
) -> String {
    let matches = inner
        .pending
        .get(username)
        .is_some_and(|p| p.account == sender);
    if !matches {
        return format!("Es gibt keine offene Anfrage von {username} für dieses Konto.");
    }
    let request = inner.pending.remove(username).expect("checked");
    inner
        .declined
        .insert((username.to_owned(), sender.to_owned()), now);
    info!(person = %username, account = %sender, "!link: the account declined");
    if let Some(person) = people.by_username(username) {
        let key = format!("link-declined:{username}:{sender}:{}", secs(request.at));
        let text = format!("❌ {sender} hat die Verknüpfung abgelehnt.");
        if let Err(e) = chat.message_person(&person.matrix.house, &text, &key).await {
            info!(person = %username, "!link: telling the house account failed: {e:#}");
        }
    }
    format!("In Ordnung: dieses Konto wird nicht mit {username} verknüpft.")
}

/// Set `person`'s preferred account to `target` (None: the house account).
async fn prefer(
    inner: &mut Inner,
    dir: &impl Links,
    person: &Person,
    target: Option<OwnedUserId>,
    now: SystemTime,
    admin: bool,
) -> String {
    let (linked, _) = inner.links(person);
    let preferred = match target {
        None => None,
        Some(a) if a == person.matrix.house => None,
        Some(a) if linked.contains(&a) => Some(a),
        Some(a) => {
            return if admin {
                format!("{a} is not linked to {}.", person.username)
            } else {
                format!("{a} ist nicht mit deinem Konto verknüpft: verknüpfe es zuerst mit `!link {a}`.")
            };
        }
    };
    let address = preferred.as_ref().unwrap_or(&person.matrix.house).clone();
    let done = if admin {
        format!(
            "✅ {} is now invited and written to at {address}.",
            person.username
        )
    } else {
        format!(
            "✅ Ab jetzt lade ich dich mit {address} in die Räume des Hauses ein und schreibe dir \
             dort. Deine anderen Konten bleiben noch eine Weile in den Räumen."
        )
    };
    write(inner, dir, person, linked, preferred, now, done, admin).await
}

/// Write `person`'s links; `done` is the answer when the directory takes them.
#[allow(clippy::too_many_arguments)]
async fn write(
    inner: &mut Inner,
    dir: &impl Links,
    person: &Person,
    linked: Vec<OwnedUserId>,
    preferred: Option<OwnedUserId>,
    now: SystemTime,
    done: String,
    admin: bool,
) -> String {
    match dir
        .set_matrix(&person.id, &linked, preferred.as_deref())
        .await
    {
        Ok(Written::Done) => {
            info!(person = %person.username, linked = linked.len(), preferred = ?preferred, "!link: the links are written");
            inner
                .written
                .insert(person.username.clone(), (linked, preferred, now));
            done
        }
        Ok(refused) => {
            warn!(person = %person.username, ?refused, "!link: the directory refused the links");
            match (refused, admin) {
                (Written::Conflict, true) => "❌ The directory refuses: an account is linked to someone else or on the house's server.".to_owned(),
                (Written::Conflict, false) => "❌ Das Verzeichnis nimmt das nicht an: das Konto ist schon mit jemand anderem verknüpft oder liegt auf dem Server des Hauses.".to_owned(),
                (Written::UnknownPerson, true) => "❌ The directory does not know the person.".to_owned(),
                (Written::UnknownPerson, false) => "❌ Das Verzeichnis kennt dich nicht (mehr). Bitte frag die Admins.".to_owned(),
                (_, true) => "❌ The directory refuses the preferred account.".to_owned(),
                (_, false) => "❌ Das Verzeichnis nimmt das bevorzugte Konto nicht an.".to_owned(),
            }
        }
        Err(e) => {
            warn!(person = %person.username, "!link: writing the links failed: {e:#}");
            if admin {
                format!("⚠️ Nothing changed, the directory cannot be written now: {e:#}")
            } else {
                "⚠️ Das Verzeichnis ist gerade nicht erreichbar; nichts wurde geändert. Bitte \
                 versuch es gleich noch einmal."
                    .to_owned()
            }
        }
    }
}

fn secs(at: SystemTime) -> u64 {
    at.duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// What the external account is asked (German). It names only the username.
fn question(username: &str, account: &UserId) -> String {
    format!(
        "🔗 Das Hauskonto `{username}` möchte dieses Konto ({account}) mit sich verknüpfen. Dann \
         kann es die Bots des Hauses hier erreichen und einladen.\n\n\
         Bist du das? Dann antworte hier innerhalb von 30 Minuten mit `!link confirm {username}`. \
         Wenn nicht: `!link decline {username}`, oder antworte einfach nicht.\n\n\
         ⚠️ Bestätige nur, wenn du selbst gerade darum gebeten hast."
    )
}

fn not_yours() -> String {
    "🏠 Ich kenne dieses Konto nicht als das einer Person, die hier wohnt. Schreib mir von deinem \
     Hauskonto aus (dem Matrix-Konto auf dem Server des Hauses)."
        .to_owned()
}

fn usage() -> String {
    "**Matrix-Konten verknüpfen**\n\
     - `!link @konto:server`: ein Konto auf einem anderen Server verknüpfen (von deinem \
       Hauskonto aus); das Konto bestätigt mit `!link confirm <benutzername>`\n\
     - `!link prefer @konto:server` oder `!link prefer house`: wo ich dich einlade und \
       anschreibe (`!link prefer` allein: dieses Konto)\n\
     - `!link remove @konto:server`: eine Verknüpfung lösen\n\
     - `!link cancel`: eine offene Anfrage zurücknehmen\n\
     - `!link`: was verknüpft ist"
        .to_owned()
}

#[cfg(test)]
mod tests;
