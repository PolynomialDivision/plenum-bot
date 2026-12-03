//! What happens when: every minute [`Engine::tick`] walks the plenums and their meetings,
//! and the chat commands land here too. Outline and Matrix are behind [`Wiki`] and [`Chat`],
//! so the whole flow is tested with fakes. The dates are the plenum's Nextcloud calendar
//! (`apply_calendar`, read by main.rs): a meeting is one of its occurrences, found again by
//! its ID, so moving it in the calendar moves the meeting with its protocol (renamed,
//! announced again), and one that leaves the calendar before it began is cancelled (said
//! once in the room; the protocol stays in the wiki). While the calendar cannot be read,
//! nothing changes.
//!
//! A meeting goes through
//!   prepare  (`prepare_days` before: the protocol from the template, chat items added)
//!   announce (the link in the plenum's room)
//!   remind   (`remind_minutes` before the start)
//!   close    (`close_after_hours` after the end, or `!minutes done`: the result box, the
//!            decisions into the decision list, the summary)
//! and each step is saved when done, so a restart neither repeats nor skips one. An error in
//! one meeting is logged and retried at the next tick; the other meetings go on. Everything
//! runs under one lock: a tick and a command never interleave (a command may wait for a slow
//! tick, at most the Outline and Matrix timeouts).
//!
//! Every plenum has its area in the wiki (`setup`): the collection with the access its config
//! asks for, the template, the decision list, the rules people keep, the document the
//! protocols are filed under, and an overview the bot writes anew whenever it changes (the
//! next dates, open tasks, the latest decisions). Open tasks of a closed protocol go into the
//! next one as a checklist. A plenum with a group also keeps its room's members in line with
//! it (`sync_members`, `crate::membership`): one account per person and room, the one
//! they chose, with a handover for the others that never removes a person's last account in
//! the room (the chosen one is invited once more per handover when it is not there, and the
//! others stay while it is neither joined nor invited).
//!
//! The bot never rewrites a protocol people write in: chat items go in with Outline's
//! `patch` (only the marker line is replaced), everything else is appended. A full rewrite
//! would go through Outline's Markdown, which does not survive every text (a literal `[x]`
//! comes back as a checkbox).
//!
//! The parts, each in its own file under `engine/`: `meetings.rs` (the calendar, the meetings'
//! steps, their commands), `close.rs` (the close of the minutes), `areas.rs` (the wiki areas),
//! `settings.rs` (a plenum's own settings), `members.rs` (the rooms' members), `handovers.rs`
//! (what people and admins hear about their accounts) and `chat_flow.rs` (minutes from the
//! chat); their tests are under `engine/tests/`.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
};

use anyhow::{Context, Result};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use chrono_tz::Tz;
use mxbot_common::{
    admin::Admins,
    directory::{Choice, Contact, Invalid, People, Snapshot},
    matrix_sdk::ruma::{OwnedRoomId, OwnedUserId, RoomId, UserId},
};
use tokio::sync::Mutex;
use tracing::{error, info, warn};

mod areas;
mod chat_flow;
mod close;
mod follow;
mod handovers;
mod meetings;
mod members;
mod settings;
#[cfg(test)]
mod takeover_tests;
pub use chat_flow::{ChatMessage, Origin};

use crate::{
    calendar::Occurrence,
    commands::{Command, When},
    config::{self, Access, Messages, Plenum, Publication},
    former,
    membership::{self, Confirm, Gate, Member, Presence, Rule},
    page, plenum_settings, protocol,
    schedule::{self, MeetingKey},
    state::{Carried, CarriedTopic, LinkMessage, Meeting, State, Top},
    stay,
};

/// A document as the bot needs it.
#[derive(Clone, Debug, PartialEq)]
pub struct Doc {
    pub id: String,
    pub title: String,
    pub text: String,
    pub url: String,
    /// Nobody (the bot neither) changed it since it was made.
    pub untouched: bool,
    /// Archived in the wiki: still there, but nobody writes in it.
    pub archived: bool,
    pub collection_id: Option<String>,
    pub parent_id: Option<String>,
}

/// The wiki (Outline in production).
#[allow(async_fn_in_trait)]
pub trait Wiki {
    /// The collection's ID: `known` (the one used last time, renamed to `name` if its name
    /// differs) while it exists, else the one named `name` (never for a private one: someone
    /// else's would keep its members), else a new one; set to `access` (everyone writes;
    /// everyone reads; nobody but its groups) if it is not. `group`: the plenum's own group
    /// ([`Wiki::grant_group`]), so a house group that is it too keeps writing (`outline.rs`).
    async fn ensure_collection(
        &self,
        known: Option<&str>,
        name: &str,
        access: Access,
        group: Option<&str>,
    ) -> Result<String>;
    /// The wiki group `group` may write in the collection; false when the wiki has no such
    /// group (yet: outline-roles makes it from the directory).
    async fn grant_group(&self, collection_id: &str, group: &str) -> Result<bool>;
    /// The collection's pins `(pin, document)`, shown above its documents; None when the
    /// wiki does not let the bot see or make them (its key has no `pins.*`).
    async fn pins(&self, collection_id: &str) -> Result<Option<Vec<(String, String)>>>;
    /// The document pinned in the collection (once); false when the wiki does not let the bot.
    async fn pin(&self, collection_id: &str, doc_id: &str) -> Result<bool>;
    /// false when the wiki does not let the bot; a pin that is gone counts as removed.
    async fn unpin(&self, pin_id: &str) -> Result<bool>;
    /// A live document with exactly this title in the collection.
    async fn find_doc(&self, collection_id: &str, title: &str) -> Result<Option<Doc>>;
    async fn create_doc(
        &self,
        id: &str,
        collection_id: &str,
        parent_id: Option<&str>,
        title: &str,
        text: &str,
    ) -> Result<Doc>;
    async fn rename(&self, id: &str, title: &str) -> Result<()>;
    /// Replace the whole text: only for the overview, which the bot alone writes.
    async fn replace(&self, id: &str, text: &str) -> Result<()>;
    /// None when it does not exist or is deleted (not when access is refused: that is an error).
    async fn doc(&self, id: &str) -> Result<Option<Doc>>;
    /// Replace the first `find` in the document with `text`, nothing else; false when `find`
    /// is not in it.
    async fn patch(&self, id: &str, find: &str, text: &str) -> Result<bool>;
    async fn append(&self, id: &str, text: &str) -> Result<()>;
    /// A URL path as a link people can open.
    fn link(&self, path: &str) -> String;
    /// Into the trash (Outline keeps it 30 days); false when it is gone already.
    async fn delete(&self, id: &str) -> Result<bool>;
    /// Archived: out of the collection's tree, still readable and restorable at any time;
    /// false when it is gone.
    async fn archive(&self, id: &str) -> Result<bool>;
}

/// The chat (Matrix in production).
#[allow(async_fn_in_trait)]
pub trait Chat {
    /// Send Markdown with this transaction ID (a resend with the same ID is dropped). Every
    /// message into a plenum's room says what it is ([`Notice`]): [`sends`] decides.
    async fn send(&self, room: &RoomId, markdown: &str, notice: Notice, txn: &str) -> Result<()>;
    /// [`Self::send`], pinging `users` (Matrix mentions); the message's event ID.
    async fn send_mentioning(
        &self,
        room: &RoomId,
        markdown: &str,
        users: &[OwnedUserId],
        notice: Notice,
        txn: &str,
    ) -> Result<String>;
    /// [`Self::send`], giving back the message's event ID (to edit it later).
    async fn post(
        &self,
        room: &RoomId,
        markdown: &str,
        notice: Notice,
        txn: &str,
    ) -> Result<String>;
    /// Replace the text of the bot's own message `event` (`txn` as for [`Self::send`]).
    async fn edit(&self, room: &RoomId, event: &str, markdown: &str, txn: &str) -> Result<()>;
    /// A reaction `key` to `event`.
    async fn react(&self, room: &RoomId, event: &str, key: &str, txn: &str) -> Result<String>;
    /// The bot's reaction `reaction` (its event) taken back.
    async fn unreact(&self, room: &RoomId, reaction: &str, txn: &str) -> Result<()>;
    /// A reply in the thread `thread`, quoting `event`, pinging nobody; the reply's event ID.
    async fn reply(
        &self,
        room: &RoomId,
        thread: &str,
        event: &str,
        markdown: &str,
        txn: &str,
    ) -> Result<String>;
    /// One `m.room.pinned_events` from the list as the server has it: `pin` added last,
    /// `unpin` taken out, everything else kept; false when the bot may not.
    async fn set_pins(&self, room: &RoomId, pin: Option<&str>, unpin: &[String]) -> Result<bool>;
    /// Who is in the room, joined or invited.
    async fn members(&self, room: &RoomId) -> Result<Vec<Member>>;
    async fn invite(&self, room: &RoomId, user: &UserId) -> Result<()>;
    /// Remove someone (also an open invitation), with the reason they see.
    async fn remove(&self, room: &RoomId, user: &UserId, reason: &str) -> Result<()>;
    /// Tell the admins, in their direct chats with the bot. `key` is the same for the same
    /// notice: a resend (after a restart) is dropped.
    async fn tell_admins(&self, markdown: &str, key: &str) -> Result<()>;
    /// Write to `user` in their private chat with the bot (made when there is none); `key` as
    /// for [`Self::tell_admins`]. Fails with [`AskAgain`] when the server could not say whether
    /// their chat is private: nothing was sent.
    async fn message_person(&self, user: &UserId, markdown: &str, key: &str) -> Result<()>;
    /// The room an alias (`#name:server`) points to.
    async fn resolve_alias(&self, alias: &str) -> Result<OwnedRoomId>;
}

/// What [`Chat::message_person`] fails with when the server could not say whether the person's
/// chat is private: nothing was sent, and the notice is not counted as tried (it goes out in a
/// later round).
#[derive(Debug)]
pub struct AskAgain;

impl std::fmt::Display for AskAgain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the server could not say whether the chat is private")
    }
}

impl std::error::Error for AskAgain {}

/// Where a command comes from: what the overview may show there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scope {
    /// A plenum's room, or the bot's own room: private plenums only in their own room.
    Room,
    /// An admin's private chat with the bot: everything.
    AdminDm,
}

/// What a message into a plenum's room is (docs/PLENUM-PAGES.md §5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    /// The link to a meeting's new page (the one message of `messages quiet`).
    Link,
    /// The meeting moved or is back after a cancellation: a new message with the link.
    Moved,
    Reminder,
    Cancelled,
    /// The summary or the closed note after the meeting.
    Summary,
    /// A setting changed from somewhere else (an admin's direct chat).
    Setting,
    /// No chat minutes came for a meeting yet (docs/CHAT-MINUTES.md).
    MinutesMissing,
    /// The fill-in template for chat minutes, after the reminder.
    Template,
}

/// Whether the bot posts `notice` by itself in a plenum with these `messages`.
pub fn sends(messages: Messages, notice: Notice) -> bool {
    messages == Messages::All || notice == Notice::Link
}

/// What a cancelled meeting's page has after its title.
const CANCELLED: &str = " (cancelled)";

/// Attempts at the result box before the close goes on without it.
const BOX_ATTEMPTS: u32 = 3;

/// How often the area of a plenum (collection access, documents, filing) is checked.
const AREA_EVERY: Duration = Duration::hours(1);

/// Dates the overview lists.
const OVERVIEW_DATES: usize = 4;

/// What a tick could not do (each is logged as well): the ticker reports it as its health.
#[derive(Debug, Default)]
pub struct TickReport {
    /// Real failures: the state not saved, the wiki refusing the bot (a token or a right).
    pub failed: Vec<String>,
    /// The wiki unreachable or failing on its side: an outage, retried at the next tick.
    pub unavailable: Vec<String>,
}

/// The context of an error of the room (a message the homeserver did not take): the report
/// counts it as a failure.
const ROOM: &str = "the room";

impl TickReport {
    /// A meeting's step: the room failing is a failure, the wiki as [`Self::wiki`].
    fn step(&mut self, text: String, e: &anyhow::Error) {
        if e.chain().any(|c| c.to_string() == ROOM) {
            self.failed.push(text)
        } else {
            self.wiki(text)
        }
    }

    /// A wiki error: a refusal (401, 403) is a failure, anything else an outage.
    fn wiki(&mut self, text: String) {
        let refused = ["401", "403", "Unauthorized", "Forbidden"]
            .iter()
            .any(|m| text.contains(m));
        if refused {
            self.failed.push(text)
        } else {
            self.unavailable.push(text)
        }
    }
}

pub struct Engine<W, C> {
    pub plenums: Vec<Plenum>,
    pub tz: Tz,
    pub wiki: W,
    pub chat: C,
    /// The configured admins and those of `[security] admin_groups` (the members loop keeps
    /// them in line with the directory).
    pub admins: Admins,
    /// The bot's own account (never removed from a room); None: rooms are not managed.
    pub me: Option<OwnedUserId>,
    /// `[members] keep`: never removed from a room.
    pub keep: HashSet<OwnedUserId>,
    /// `[members] ask_to_choose`: write to members who have not chosen their account.
    pub ask_to_choose: bool,
    /// `[members] choose_url`: where they choose it.
    pub choose_url: Option<String>,
    /// `[members] handover_days`, `handover_max_days`: how long a member's other accounts stay
    /// in a room after they chose one.
    pub grace: membership::Grace,
    /// How old the directory's last good read may be before no room changes
    /// (`[directory] stale_after_minutes`).
    pub stale_after: std::time::Duration,
    /// `[members] subtenant_groups`: they live here too, for the kitchens' rooms
    /// ([`members::room_rule`]).
    pub subtenant_groups: Vec<String>,
    /// `[members] stay_reminder_days`: the admins hear of a stay's end this many days before
    /// ([`crate::stay`]).
    pub stay_reminder_days: u32,
    /// The directory's last good read (for an admin's `!members confirm`).
    snapshot: std::sync::Mutex<Option<Arc<Snapshot>>>,
    /// One round of the rooms at a time: the directory loop's and an admin's confirmation.
    members_round: Mutex<()>,
    /// Where people open the calendars (Nextcloud's calendar app), for the links.
    pub calendar_url: Option<String>,
    /// The account of each person by the name the wiki shows for them (and by their login),
    /// from the last read of the directory: their chosen one, else the house account; None
    /// for a name two people share.
    accounts_by_name: std::sync::Mutex<HashMap<String, Option<OwnedUserId>>>,
    /// `[minutes]`: minutes from the chat (`chat_flow.rs`).
    pub minutes: config::MinutesConfig,
    /// `[topics] pin_reaction`: 📌 on a message in a plenum's room makes it a topic, as `!top`
    /// as a reply to it does ([`Self::pin`]).
    pub pin_topics: bool,
    pub(crate) state: Mutex<State>,
    state_path: PathBuf,
    /// The plenums whose area was checked since the start: a restart (a deploy with a new
    /// name, say) checks every area at once, not only an hour after the last check.
    areas_checked: std::sync::Mutex<HashSet<String>>,
}

/// Who sent a command.
pub struct Sender {
    pub id: OwnedUserId,
    pub name: String,
}

/// What of a meeting's minutes goes into the room: its own setting, else the plenum's.
fn publication(p: &Plenum, m: &Meeting) -> Publication {
    m.publication.unwrap_or(p.publication)
}

/// The meeting `id` of plenum `p` in the state (it must exist).
fn meeting<'a>(st: &'a mut State, p: &Plenum, id: &str) -> &'a mut Meeting {
    st.plenums
        .get_mut(&p.key)
        .and_then(|ps| ps.meetings.get_mut(id))
        .expect("the meeting is in the state")
}

impl<W: Wiki, C: Chat> Engine<W, C> {
    pub fn new(
        plenums: Vec<Plenum>,
        tz: Tz,
        wiki: W,
        chat: C,
        admins: impl Into<Admins>,
        state: State,
        state_path: PathBuf,
    ) -> Self {
        Self {
            plenums,
            tz,
            wiki,
            chat,
            admins: admins.into(),
            me: None,
            keep: HashSet::new(),
            ask_to_choose: false,
            choose_url: None,
            grace: membership::Grace::default(),
            stale_after: std::time::Duration::from_secs(3600),
            subtenant_groups: Vec::new(),
            stay_reminder_days: 14,
            snapshot: std::sync::Mutex::new(None),
            members_round: Mutex::new(()),
            calendar_url: None,
            accounts_by_name: std::sync::Mutex::new(HashMap::new()),
            minutes: config::MinutesConfig::default(),
            pin_topics: true,
            state: Mutex::new(state),
            state_path,
            areas_checked: std::sync::Mutex::new(HashSet::new()),
        }
    }

    pub fn rooms(&self) -> HashSet<OwnedRoomId> {
        self.plenums.iter().map(|p| p.room.clone()).collect()
    }

    fn today(&self, now: DateTime<Utc>) -> NaiveDate {
        now.with_timezone(&self.tz).date_naive()
    }

    /// The state on disk. Every step saves before its side effect (the document's ID, the
    /// message's transaction ID): a step whose save fails must not go on, or a restart would
    /// do it again.
    pub(crate) async fn save(&self, st: &State) -> Result<()> {
        st.save(&self.state_path).await.context("saving the state")
    }

    /// For the places that cannot stop: logged, tried again at the next save.
    async fn save_or_log(&self, st: &State) {
        if let Err(e) = self.save(st).await {
            error!("{e:#}");
        }
    }

    /// Everything that is due. Errors are logged per meeting; the others go on. The report
    /// says what failed, for the ticker's health (main.rs).
    pub async fn tick(&self, now: DateTime<Utc>) -> TickReport {
        let mut report = TickReport::default();
        let mut st = self.state.lock().await;
        for base in &self.plenums {
            let p = &self.effective(&st, base);
            self.follow_calendar(&mut st, p, now).await;
            self.check_sections(&mut st, p, now).await;
            if let Err(e) = self.file_pending(&mut st, p, now).await {
                report.wiki(format!("{}: chat minutes: {e:#}", p.key));
            }
            self.tick_plenum(&mut st, p, now, &mut report).await;
            if let Err(e) = self.follow_pages(&mut st, p, now).await {
                report.step(format!("{}: a closed page: {e:#}", p.key), &e);
            }
            if let Err(e) = self.carry_topics_on(&mut st, p).await {
                warn!(plenum = %p.key, "Topics onto the next page (again at the next tick): {e:#}");
                report.wiki(format!("{}: topics onto the next page: {e:#}", p.key));
            }
            if let Err(e) = self.tick_area(&mut st, p, now).await {
                warn!(plenum = %p.key, "Wiki area: {e:#}");
                report.wiki(format!("{}: wiki area: {e:#}", p.key));
            }
            st.plenums.entry(p.key.clone()).or_default().prune();
            if let Some(pm) = st.minutes.plenums.get_mut(&p.key) {
                pm.prune(now);
            }
            if let Some(room) = st.settings.plenums.get_mut(&p.key) {
                room.prune(now);
            }
        }
        if let Err(e) = self.save(&st).await {
            error!("{e:#}");
            report.failed.push(format!("state not saved: {e:#}"));
        }
        report
    }

    // ── Commands ────────────────────────────────────────────────────────────────

    fn plenums_in(&self, room: &RoomId) -> Vec<&Plenum> {
        self.plenums.iter().filter(|p| p.room == room).collect()
    }

    /// The plenum a command is for: the named one, or the only one of the room.
    fn pick<'a>(&'a self, room: &RoomId, key: Option<&str>) -> Result<&'a Plenum, String> {
        let here = self.plenums_in(room);
        match key {
            Some(k) => here
                .into_iter()
                .find(|p| p.key == k)
                .ok_or_else(|| format!("There is no plenum “{k}” here. {}", self.keys_hint(room))),
            None => match here.as_slice() {
                [one] => Ok(one),
                [] => Err("There is no plenum in this room.".to_owned()),
                _ => Err(format!(
                    "There are several plenums here; please add which one. {}",
                    self.keys_hint(room)
                )),
            },
        }
    }

    fn keys_hint(&self, room: &RoomId) -> String {
        let keys: Vec<String> = self
            .plenums_in(room)
            .iter()
            .map(|p| format!("`{}` ({})", p.key, p.name))
            .collect();
        if keys.is_empty() {
            String::new()
        } else {
            format!("Plenums here: {}", keys.join(", "))
        }
    }

    /// Closing the minutes after the meeting: the organizers (everyone in the room when there
    /// are none), admins.
    fn may_organize(&self, p: &Plenum, user: &UserId) -> bool {
        p.organizers.is_empty() || self.may_close_early(p, user)
    }

    /// Closing them while the meeting is still on: only the organizers named in the config and
    /// the admins (a close is final: what is decided afterwards misses the decision list).
    fn may_close_early(&self, p: &Plenum, user: &UserId) -> bool {
        p.organizers.contains(user) || self.admins.contains(user)
    }

    /// A command from a room; the answer for the room.
    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn command(
        &self,
        room: &RoomId,
        sender: &Sender,
        cmd: Command,
        now: DateTime<Utc>,
    ) -> String {
        self.command_in(room, sender, cmd, now, Scope::Room).await
    }

    /// A command from `room` (`scope`: an admin's private chat sees every plenum).
    pub async fn command_in(
        &self,
        room: &RoomId,
        sender: &Sender,
        cmd: Command,
        now: DateTime<Utc>,
        scope: Scope,
    ) -> String {
        self.answer(room, sender, cmd, Origin::default(), now, scope)
            .await
            .join("\n\n")
    }

    /// A command and the messages it is about (`origin`: the one it answers, or its own
    /// when it carries minutes); the answers for the room, in order (none when the thread says
    /// it all).
    pub async fn answer(
        &self,
        room: &RoomId,
        sender: &Sender,
        cmd: Command,
        origin: Origin,
        now: DateTime<Utc>,
        scope: Scope,
    ) -> Vec<String> {
        const ORGANIZERS_ONLY: &str = "⛔ Only the organizers may do that here.";
        // the rooms' held removals: an admin in their direct chat with the bot only
        match (&cmd, scope) {
            (Command::Members | Command::ConfirmRemovals { .. }, Scope::Room) => {
                return vec![
                    "⛔ `!members` works in an admin's direct chat with me only.".to_owned(),
                ]
            }
            (Command::Members, Scope::AdminDm) => return vec![self.members_overview(now).await],
            (Command::ConfirmRemovals { room, digest }, Scope::AdminDm) => {
                return vec![self.confirm_removals(room, digest, now).await]
            }
            (Command::Migrate { .. }, Scope::Room) => {
                return vec![
                    "⛔ `!minutes migrate` works in an admin's direct chat with me only."
                        .to_owned(),
                ]
            }
            (Command::Migrate { apply }, Scope::AdminDm) => {
                return vec![self.migrate(*apply, now).await]
            }
            _ => {}
        }
        let mut st = self.state.lock().await;
        let answer = match cmd {
            Command::Help => help(self.pin_topics),
            // `!minutes` as a reply: the message it answers is minutes
            Command::Overview(key) if origin.replied.is_some() => {
                self.take_command(&mut st, room, sender, key.as_deref(), None, origin, now)
                    .await
            }
            Command::Overview(key) => self.list(&mut st, room, key.as_deref(), now, scope),
            Command::Take { key, when, text } => {
                let origin = match text {
                    Some(_) => origin,
                    None => Origin {
                        this: None,
                        replied: origin.replied,
                    },
                };
                self.take_command(&mut st, room, sender, key.as_deref(), when, origin, now)
                    .await
            }
            Command::ChatTemplate(key) => match self.pick(room, key.as_deref()) {
                Ok(p) => {
                    let p = self.effective(&st, p);
                    self.template_command(&mut st, &p, now).await
                }
                Err(e) => e,
            },
            Command::Undo(key) => {
                self.undo_command(&mut st, room, sender, key.as_deref(), origin.replied, now)
                    .await
            }
            Command::Top { key, text } => match self.pick(room, key.as_deref()) {
                Ok(p) => self.add_top(&mut st, p, sender, &text, now).await,
                Err(e) => e,
            },
            Command::Close(key) => match self.pick(room, key.as_deref()) {
                Ok(p) if !self.may_organize(p, &sender.id) => ORGANIZERS_ONLY.to_owned(),
                Ok(p) => self.request_close(&mut st, p, &sender.id, now),
                Err(e) => e,
            },
            Command::Publish { key, mode, when } => match self.pick(room, key.as_deref()) {
                Ok(p) => {
                    self.set_publication(&mut st, p, &sender.id, mode, when, now)
                        .await
                }
                Err(e) => e,
            },
            Command::Settings(key) => match self.pick_for_settings(room, key.as_deref(), scope) {
                Ok(p) => self.settings_text(&st, p, &sender.id, room),
                Err(e) => e,
            },
            Command::Set { key, name, value } => {
                match self.pick_for_settings(room, key.as_deref(), scope) {
                    Ok(p) => {
                        self.change_setting(&mut st, p, sender, room, &name, Some(&value), now)
                            .await
                    }
                    Err(e) => e,
                }
            }
            Command::Reset { key, name } => {
                match self.pick_for_settings(room, key.as_deref(), scope) {
                    Ok(p) => {
                        self.change_setting(&mut st, p, sender, room, &name, None, now)
                            .await
                    }
                    Err(e) => e,
                }
            }
            Command::Invalid(why) => why,
            Command::Members | Command::ConfirmRemovals { .. } | Command::Migrate { .. } => {
                unreachable!("answered above")
            }
        };
        self.save_or_log(&st).await;
        drop(st);
        [answer].into_iter().filter(|a| !a.is_empty()).collect()
    }
}

/// The help (`!plenum help`); `pin`: with the line for 📌 ([`Engine::pin_topics`]).
pub fn help(pin: bool) -> String {
    let pin = if pin {
        "📌 on a message: the same as replying to it with `!top`\n"
    } else {
        ""
    };
    format!(
        "📋 **Plenum bot**\n\n\
     Each meeting has a page in the wiki: its topics, prepared there, and its minutes. Add a \
     topic as a heading under \"Topics\"; at the plenum its result goes after \"Result:\", \
     a decision as a line starting with \"Decision:\". A topic whose result stays empty \
     comes onto the next page.\n\n\
     `!plenum`: the next plenum and its page\n\
     `!top <topic>`: a topic onto the next page (the next lines: what it is about); or reply \
     to a message with `!top`\n\
     {pin}\
     `!plenum settings`: what the bot posts here and when (`!plenum set <name> <value>`, \
     `!plenum reset <name>`)\n\
     `!minutes done`: close the page now (result, decisions)\n\
     `!minutes confidential`, `!minutes link`, `!minutes full`: nothing from the page in the \
     chat, only the link, or the summary, for the meeting that is on or comes next; for \
     another add its day: `!minutes confidential 14.11.`\n\n\
     Minutes in the chat (when the bot takes them): a message whose first line starts with \
     \"Minutes\" or \"Protokoll\" is filed in the wiki below the meeting's page, and followed \
     when it is edited or deleted. Lines that start with \"Decision:\", \"Task:\", \
     \"Postponed:\" or \"Done:\" (also Beschluss, Aufgabe, Vertagt, Erledigt) are tracked.\n\
     `!minutes` as a reply: that message is the minutes (`!minutes 14.11.`: of that day's \
     meeting); `!minutes`, a line break and the minutes: the same in one message\n\
     `!minutes undo` (as a reply, or for your latest): not the minutes after all\n\
     `!minutes template`: the fill-in template\n\n\
     The meetings are in the plenum's Nextcloud calendar: add, move or cancel them there, or \
     make a series; the bot follows it. With several plenums in a room, add the key: \
     `!top kitchen-floor-1 dishwasher`."
    )
}

/// Shared by the tests of this module.
#[cfg(test)]
pub(crate) mod fakes;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tick_report_tests {
    use super::TickReport;

    #[test]
    fn a_wiki_refusal_is_a_failure_an_outage_is_not() {
        let mut report = TickReport::default();
        report.wiki("house: wiki area: HTTP 401 Unauthorized".into());
        report.wiki("house: wiki area: error sending request: connection refused".into());
        report.wiki("house: topics onto the next page: HTTP 502".into());
        assert_eq!(report.failed.len(), 1);
        assert_eq!(report.unavailable.len(), 2);
    }
}
