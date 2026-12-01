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
//!   close    (`close_after_hours` after the end, or `!minutes done`: decisions into the
//!            decision list, the PDF attached and posted, the summary)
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

mod chat_flow;
#[cfg(test)]
mod takeover_tests;
pub use chat_flow::{ChatMessage, Origin};

use crate::{
    calendar::Occurrence,
    commands::{Command, When},
    config::{self, Access, Messages, PdfConfig, Plenum, Publication},
    former,
    membership::{self, Confirm, Gate, Member, Presence, Rule},
    page, plenum_settings,
    protocol::{self, PdfNote},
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
    /// The attachment's URL path.
    async fn attach(
        &self,
        doc_id: &str,
        name: &str,
        content_type: &str,
        bytes: Vec<u8>,
    ) -> Result<String>;
    /// A URL path as a link people can open.
    fn link(&self, path: &str) -> String;
    /// Into the trash (Outline keeps it 30 days); false when it is gone already.
    async fn delete(&self, id: &str) -> Result<bool>;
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
    async fn send_file(
        &self,
        room: &RoomId,
        name: &str,
        bytes: Vec<u8>,
        notice: Notice,
        txn: &str,
    ) -> Result<()>;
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
    Pdf,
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

/// Failed attempts at the PDF (and, separately, at posting it) before it is given up; the
/// summary then goes out without it and says so.
const PDF_ATTEMPTS: u32 = 3;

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
    pub pdf: PdfConfig,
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
    /// `[members] subtenant_groups`: they live here too, for the kitchens' rooms ([`room_rule`]).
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
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        plenums: Vec<Plenum>,
        tz: Tz,
        wiki: W,
        chat: C,
        pdf: PdfConfig,
        admins: impl Into<Admins>,
        state: State,
        state_path: PathBuf,
    ) -> Self {
        Self {
            plenums,
            tz,
            wiki,
            chat,
            pdf,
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
            if let Err(e) = self.file_pending(&mut st, p, now).await {
                report.wiki(format!("{}: chat minutes: {e:#}", p.key));
            }
            self.tick_plenum(&mut st, p, now, &mut report).await;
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

    /// The plenum with its room's own settings applied (plenum_settings.rs).
    pub(crate) fn effective(&self, st: &State, base: &Plenum) -> Plenum {
        match st.settings.plenums.get(&base.key) {
            Some(room) => plenum_settings::apply(base, &room.values),
            None => base.clone(),
        }
    }

    /// The area in the wiki: checked every [`AREA_EVERY`] (and right after the start), the
    /// overview written when its text changed.
    async fn tick_area(&self, st: &mut State, p: &Plenum, now: DateTime<Utc>) -> Result<()> {
        let due = !self.areas_checked.lock().unwrap().contains(&p.key)
            || st
                .plenums
                .get(&p.key)
                .and_then(|ps| ps.area_checked)
                .is_none_or(|at| now - at >= AREA_EVERY);
        if due {
            self.setup(st, p).await?;
            st.plenums.entry(p.key.clone()).or_default().area_checked = Some(now);
            self.areas_checked.lock().unwrap().insert(p.key.clone());
            self.save(st).await?;
        }
        let overview = self.write_overview(st, p, now).await;
        if let Err(e) = self.write_pins(st, p).await {
            warn!(plenum = %p.key, "Pinning the open pages (again at the next tick): {e:#}");
        }
        overview
    }

    /// The plenum's open pages pinned in its collection (Outline shows pins above the
    /// documents, on every tab), each unpinned once closed or cancelled; only when they
    /// changed. Pins of other documents (people's) are left alone.
    async fn write_pins(&self, st: &mut State, p: &Plenum) -> Result<()> {
        let ps = st.plenums.entry(p.key.clone()).or_default();
        let Some(collection) = ps.collection_id.clone() else {
            return Ok(());
        };
        let mut open: Vec<(MeetingKey, String)> = ps
            .meetings
            .values()
            .filter(|m| m.created && !m.close.done && !m.skipped && !m.cancelled)
            .filter_map(|m| Some((m.start?, m.doc_id.clone())))
            .collect();
        open.sort();
        let wanted: Vec<String> = open.into_iter().map(|(_, d)| d).collect();
        if ps.pinned.as_ref() == Some(&wanted) {
            return Ok(());
        }
        // only what the bot pinned itself (Outline does not say who pinned): a closed page
        // someone pinned stays
        let pages: HashSet<String> = ps.pinned.iter().flatten().cloned().collect();
        let allowed = match self.wiki.pins(&collection).await? {
            None => false,
            Some(pins) => {
                let mut allowed = true;
                for (pin, doc) in &pins {
                    if pages.contains(doc) && !wanted.contains(doc) {
                        allowed &= self.wiki.unpin(pin).await?;
                    }
                }
                for doc in &wanted {
                    if !pins.iter().any(|(_, d)| d == doc) {
                        // false also for a page deleted in the wiki (Outline: 403)
                        allowed &= self.wiki.pin(&collection, doc).await?;
                    }
                }
                allowed
            }
        };
        if !allowed {
            warn!(plenum = %p.key, "The wiki did not let the bot pin or unpin a page (its key needs pins.*, it must be an admin of the collection, the page must exist): tried again when the open pages change");
        }
        st.plenums.entry(p.key.clone()).or_default().pinned = Some(wanted);
        self.save(st).await
    }

    /// The overview's text now (None until the area is set up).
    fn overview(&self, st: &mut State, p: &Plenum, now: DateTime<Utc>) -> Option<String> {
        let next = self.upcoming(st, p, now, OVERVIEW_DATES);
        let ps = st.plenums.get(&p.key)?;
        let url = |role: &str| ps.urls.get(role).map(|u| self.wiki.link(u));
        let (Some(rules), Some(decisions), Some(protocols), Some(template)) = (
            url("rules"),
            url("decisions"),
            url("protocols"),
            url("template"),
        ) else {
            return None;
        };
        let next: Vec<(MeetingKey, Option<String>, Publication)> = next
            .into_iter()
            .map(|(id, start)| {
                let m = ps.meetings.get(&id);
                let link = m.filter(|m| m.created).map(|m| self.link_of(m));
                let shared = m.map_or(p.publication, |m| publication(p, m));
                (start, link, shared)
            })
            .collect();
        let example = url("example");
        let links = protocol::OverviewLinks {
            rules: &rules,
            decisions: &decisions,
            protocols: &protocols,
            template: &template,
            example: example.as_deref(),
            calendar: self.calendar_url.as_deref(),
        };
        Some(protocol::overview_text(
            p,
            &next,
            &ps.open_tasks,
            &ps.decisions,
            &links,
        ))
    }

    async fn write_overview(&self, st: &mut State, p: &Plenum, now: DateTime<Utc>) -> Result<()> {
        let Some(text) = self.overview(st, p, now) else {
            return Ok(());
        };
        let ps = st.plenums.entry(p.key.clone()).or_default();
        if ps.overview_text.as_deref() == Some(text.as_str()) {
            return Ok(());
        }
        let Some(id) = ps.overview_doc_id.clone() else {
            return Ok(());
        };
        self.wiki.replace(&id, &text).await?;
        let ps = st.plenums.entry(p.key.clone()).or_default();
        ps.overview_text = Some(text);
        self.save(st).await?;
        Ok(())
    }

    /// The calendar as last read: an occurrence a meeting is known by keeps it, a moved one is renamed and
    /// announced again, one gone from the calendar before it began is cancelled, one that
    /// comes back is not any more.
    async fn follow_calendar(&self, st: &mut State, p: &Plenum, now: DateTime<Utc>) {
        let tz = self.tz;
        let ps = st.plenums.entry(p.key.clone()).or_default();
        if ps.calendar_read.is_none() {
            return;
        }
        let occurrences = ps.occurrences.clone();
        let ids: HashSet<&str> = occurrences.iter().map(|o| o.id.as_str()).collect();
        // A series changed "this and all future" in Nextcloud's app becomes a new event (a new
        // UID, so new IDs): an open page whose ID left the calendar takes the one occurrence
        // new to the bot on its day, and is moved rather than cancelled. (Read between the two
        // writes of such a change, it is cancelled first and back on at the next read.) So does
        // a date without a page yet that has a publication of its own (`!minutes confidential`).
        let gone: Vec<(String, MeetingKey)> = ps
            .meetings
            .iter()
            .filter(|(id, m)| {
                !ids.contains(id.as_str())
                    && (m.created || m.publication.is_some())
                    && !m.close.done
            })
            .filter_map(|(id, m)| Some((id.clone(), m.start?)))
            .filter(|(_, start)| start.start(tz) > now)
            .collect();
        for (id, start) in gone {
            let new: Vec<&Occurrence> = occurrences
                .iter()
                .filter(|o| o.start.date() == start.date())
                // an ID the bot has not seen before (not another meeting of that day)
                .filter(|o| !ps.meetings.contains_key(&o.id))
                .collect();
            if let [o] = new[..] {
                info!(plenum = %p.key, from = %id, to = %o.id, "The calendar gave the meeting another ID: its page stays");
                let m = ps.meetings.remove(&id).expect("listed above");
                ps.meetings.insert(o.id.clone(), m);
            }
        }
        // What changed is recorded here, without a call that could fail: the notices and the
        // titles below follow from it and are tried again at every tick until they went out.
        for occ in &occurrences {
            let Some(m) = ps.meetings.get_mut(&occ.id) else {
                continue;
            };
            let to_come = occ.start.start(tz) > now;
            if m.cancelled && !m.close.done {
                info!(plenum = %p.key, meeting = %occ.id, "Back in the calendar");
                m.cancelled = false;
                m.skipped = false;
                // The room was told it is cancelled: it hears that it is on again.
                if m.cancel_notice.done && to_come {
                    m.announce = Default::default();
                    m.remind = Default::default();
                    m.announce_again = true;
                }
                m.cancel_notice = Default::default();
            }
            if let Some(old) = m.start {
                if old != occ.start && m.created && !m.close.done {
                    info!(plenum = %p.key, meeting = %occ.id, from = %old, to = %occ.start, "Moved in the calendar");
                    // Still to come: announced again (at once if the room knew the old date,
                    // saying from when) and reminded of again.
                    if to_come {
                        if m.announce.done {
                            m.moved_from = Some(m.moved_from.unwrap_or(old));
                            m.announce_again = true;
                        }
                        m.announce = Default::default();
                        m.remind = Default::default();
                    }
                }
            }
            m.start = Some(occ.start);
            m.end = occ.end;
        }
        for (id, m) in ps.meetings.iter_mut() {
            if !ids.contains(id.as_str())
                && m.created
                && !m.close.done
                && !m.cancelled
                && !m.skipped
                && m.start.is_some_and(|s| s.start(tz) > now)
            {
                info!(plenum = %p.key, meeting = %id, "Gone from the calendar: cancelled");
                m.cancelled = true;
            }
        }
        // occurrences not prepared yet that left the calendar: nothing to keep, but a setting of
        // their own the admins hear of (once: the record goes)
        let kept =
            |id: &str, m: &Meeting| m.created || m.close.done || m.skipped || ids.contains(id);
        let lost: Vec<(String, MeetingKey, Publication)> = (ps.meetings.iter())
            .filter(|(id, m)| !kept(id, m))
            .filter_map(|(id, m)| Some((id.clone(), m.start?, m.publication?)))
            .collect();
        ps.meetings.retain(|id, m| kept(id, m));
        for (id, start, shared) in lost {
            warn!(plenum = %p.key, meeting = %id, "A date with a publication of its own left the calendar before its page was made");
            let text = format!(
                "⚠️ **{}**: the meeting on {} left the calendar before its page was made, and its \
                 own setting `!minutes {}` went with it. If it takes place on another date, set \
                 it again there.",
                p.name,
                schedule::describe_meeting(start),
                shared.word()
            );
            let key = format!("plenum-publication-lost-{}-{id}", p.key);
            if let Err(e) = self.chat.tell_admins(&text, &key).await {
                warn!(plenum = %p.key, "Telling the admins about a lost setting: {e:#}");
            }
        }
        self.tell_cancellations(st, p).await;
        self.retitle(st, p).await;
    }

    /// A cancelled meeting the room was told about hears that it is cancelled, once.
    async fn tell_cancellations(&self, st: &mut State, p: &Plenum) {
        let due: Vec<String> = st.plenums[&p.key]
            .meetings
            .iter()
            .filter(|(_, m)| {
                m.cancelled
                    && m.created
                    && m.announce.done
                    && !m.cancel_notice.done
                    && !m.close.done
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in due {
            if let Err(e) = self.tell_cancellation(st, p, &id).await {
                warn!(plenum = %p.key, meeting = %id, "Telling the cancellation (again at the next tick): {e:#}");
            }
        }
    }

    async fn tell_cancellation(&self, st: &mut State, p: &Plenum, id: &str) -> Result<()> {
        let m = meeting(st, p, id);
        let txn = m.cancel_notice.txn();
        let start = m.start.context("a meeting without a start")?;
        let link = self.link_of(m);
        let shared = publication(p, m);
        self.save(st).await?;
        if sends(p.messages, Notice::Cancelled) {
            self.chat
                .send(
                    &p.room,
                    &protocol::cancellation(p, start, &link, shared),
                    Notice::Cancelled,
                    &txn,
                )
                .await?;
        } else {
            // quiet: the link message says it, no new message
            let text = protocol::cancelled_link(p, start, &link, shared);
            self.edit_link(st, p, id, &text).await?;
        }
        meeting(st, p, id).cancel_notice.done = true;
        self.save(st).await
    }

    /// The meeting's link message changed to `text` (an edit, each with its own transaction;
    /// nothing without a link message, e.g. one an older image posted).
    async fn edit_link(&self, st: &mut State, p: &Plenum, id: &str, text: &str) -> Result<()> {
        let m = meeting(st, p, id);
        let Some(link) = m.link.as_mut() else {
            return Ok(());
        };
        if link.text == text {
            return Ok(());
        }
        link.edits += 1;
        let (event, txn) = (
            link.event.clone(),
            format!("plenum-edit-{}-{}", link.event, link.edits),
        );
        // the count first: a retry after a crash sends another edit (the same text), never
        // an edit the server drops as a resend
        self.save(st).await?;
        self.chat.edit(&p.room, &event, text, &txn).await?;
        if let Some(link) = meeting(st, p, id).link.as_mut() {
            link.text = text.to_owned();
        }
        self.save(st).await
    }

    /// Every open protocol's title follows its meeting's date (a move); a rename that fails is
    /// tried again at the next tick.
    async fn retitle(&self, st: &mut State, p: &Plenum) {
        let todo: Vec<(String, String, String)> = st.plenums[&p.key]
            .meetings
            .iter()
            .filter(|(_, m)| m.created && !m.close.done)
            .filter_map(|(id, m)| {
                let title = self.free_title(st, p, id, m.start?);
                (m.title.as_deref() != Some(title.as_str()))
                    .then(|| (id.clone(), m.doc_id.clone(), title))
            })
            .collect();
        for (id, doc_id, title) in todo {
            match self.wiki.rename(&doc_id, &title).await {
                Ok(()) => {
                    info!(plenum = %p.key, meeting = %id, %title, "Protocol renamed");
                    meeting(st, p, &id).title = Some(title);
                    // its chat minutes' copy follows
                    if let Some(f) = (st.minutes.plenums.get_mut(&p.key))
                        .and_then(|pm| pm.filings.get_mut(&id))
                        .filter(|f| f.created)
                    {
                        f.pending = true;
                    }
                }
                Err(e) => {
                    warn!(plenum = %p.key, meeting = %id, "Renaming the protocol (again at the next tick): {e:#}")
                }
            }
        }
    }

    /// The plenum's calendar was missing and made anew (main.rs): someone deleted it, maybe by
    /// mistake. Until it has events again, its empty reads change nothing (they would cancel
    /// every meeting).
    pub async fn calendar_remade(&self, key: &str) {
        let mut st = self.state.lock().await;
        st.plenums
            .entry(key.to_owned())
            .or_default()
            .calendar_remade = true;
        self.save_or_log(&st).await;
    }

    /// The calendar's occurrences of the plenum, as just read (main.rs, every few minutes).
    pub async fn apply_calendar(
        &self,
        key: &str,
        occurrences: Vec<Occurrence>,
        now: DateTime<Utc>,
    ) {
        let mut st = self.state.lock().await;
        let ps = st.plenums.entry(key.to_owned()).or_default();
        if ps.calendar_remade {
            if occurrences.is_empty() {
                warn!(plenum = %key, "The calendar was made anew and is empty: the dates stay as they were until it has events again");
                return;
            }
            ps.calendar_remade = false;
        }
        // One meeting per start: an event entered twice (or a single event at a series' time)
        // is one meeting. An occurrence the bot keeps something of (a page, a publication set
        // for it) is never dropped; of the others at that time only the first stays when none
        // of them has anything.
        let mut occurrences = occurrences;
        let kept = |id: &str| {
            ps.meetings
                .get(id)
                .is_some_and(|m| m.created || m.close.done || m.publication.is_some())
        };
        occurrences
            .sort_by(|a, b| (a.start, !kept(&a.id), &a.id).cmp(&(b.start, !kept(&b.id), &b.id)));
        let mut last: Option<MeetingKey> = None;
        occurrences.retain(|o| {
            let first = last != Some(o.start);
            last = Some(o.start);
            first || kept(&o.id)
        });
        ps.occurrences = occurrences;
        ps.calendar_read = Some(now);
        self.save_or_log(&st).await;
    }

    async fn tick_plenum(
        &self,
        st: &mut State,
        p: &Plenum,
        now: DateTime<Utc>,
        report: &mut TickReport,
    ) {
        let today = self.today(now);
        let from = today
            - Duration::days(
                i64::from(p.duration_minutes / 1440 + 2) + i64::from(p.close_after_hours / 24 + 1),
            );
        let mut to = today + Duration::days(i64::from(p.prepare_days) + 1);
        let ps = st.plenums.entry(p.key.clone()).or_default();
        // with page_after the next meeting is in view however far away (its page opens after
        // the one before)
        if p.page_after_days.is_some() {
            if let Some(next) = (ps.occurrences.iter())
                .filter(|o| o.start.start(self.tz) > now)
                .map(|o| o.start.date())
                .min()
            {
                to = to.max(next);
            }
        }
        // The calendar's occurrences in view get their meeting.
        for occ in ps.occurrences.clone() {
            if occ.start.date() >= from && occ.start.date() <= to {
                let m = ps
                    .meetings
                    .entry(occ.id.clone())
                    .or_insert_with(|| Meeting {
                        doc_id: uuid::Uuid::new_v4().to_string(),
                        ..Default::default()
                    });
                m.start = Some(occ.start);
                m.end = occ.end;
            }
        }
        // ... and so do the open protocols, also one whose meeting left the calendar after it
        // began (it is closed as usual).
        let mut due: Vec<(MeetingKey, String)> = ps
            .meetings
            .iter()
            .filter(|(_, m)| !m.close.done && !m.skipped && !m.cancelled)
            .filter_map(|(id, m)| {
                let start = m.start?;
                (m.created || (start.date() >= from && start.date() <= to))
                    .then(|| (start, id.clone()))
            })
            .collect();
        due.sort();
        for (_, id) in due {
            if let Err(e) = self.tick_meeting(st, p, &id, now, report).await {
                warn!(plenum = %p.key, meeting = %id, "{e:#}");
                report.step(format!("{}: meeting {id}: {e:#}", p.key), &e);
            }
        }
        // a cancelled meeting's page, once its time is over: its topics move on, and that is all
        let over: Vec<String> = st.plenums[&p.key]
            .meetings
            .iter()
            .filter(|(_, m)| m.cancelled && m.created && !m.close.done)
            .filter(|(_, m)| m.start.is_some() && self.end_of(p, m) <= now)
            .map(|(id, _)| id.clone())
            .collect();
        for id in over {
            if let Err(e) = self.close_cancelled(st, p, &id).await {
                warn!(plenum = %p.key, meeting = %id, "A cancelled meeting's topics (again at the next tick): {e:#}");
                report.step(format!("{}: cancelled meeting {id}: {e:#}", p.key), &e);
            }
        }
    }

    /// A cancelled meeting's page after its time: all its topics wait for the next page;
    /// nothing else happens (no decisions list, PDF or message).
    async fn close_cancelled(&self, st: &mut State, p: &Plenum, id: &str) -> Result<()> {
        let (doc_id, start, link, shared) = {
            let m = meeting(st, p, id);
            let start = m.start.context("a meeting without a start")?;
            (m.doc_id.clone(), start, self.link_of(m), publication(p, m))
        };
        if let Some(doc) = self.wiki.doc(&doc_id).await? {
            // the meeting did not take place: every topic moves on
            let topics = page::topics(&doc.text);
            self.keep_topics(st, p, &topics, start, &link, shared);
        }
        let m = meeting(st, p, id);
        m.close.topics_read = true;
        m.close.done = true;
        info!(plenum = %p.key, meeting = %id, "Cancelled meeting over: its topics move on");
        self.save(st).await
    }

    /// `topics` of the meeting at `from` into the state, to go onto the next page (once: a
    /// repeated read replaces them).
    fn keep_topics(
        &self,
        st: &mut State,
        p: &Plenum,
        topics: &[page::Topic],
        from: MeetingKey,
        link: &str,
        shared: Publication,
    ) {
        let ps = st.plenums.entry(p.key.clone()).or_default();
        ps.open_topics.retain(|t| t.from != from);
        for t in topics {
            let block = page::carried_block(t, from.date(), link);
            ps.open_topics.push(CarriedTopic {
                heading: page::block_heading(&block).to_owned(),
                block,
                from,
                publication: shared,
                written_to: None,
            });
        }
    }

    /// The topics waiting in the state into the next page that is made (each into the first
    /// page after its meeting). One that the page has already (its heading) is dropped from the
    /// state, so it is only dropped once seen there, at a later tick than it was written; one
    /// written there and still not seen at the next tick is dropped too, with a warning (the
    /// page's topics are not where the bot reads them). The meeting takes the stricter
    /// publication of the one it comes from.
    async fn carry_topics_on(&self, st: &mut State, p: &Plenum) -> Result<()> {
        let waiting = st
            .plenums
            .get(&p.key)
            .map(|ps| ps.open_topics.clone())
            .unwrap_or_default();
        if waiting.is_empty() {
            return Ok(());
        }
        let mut changed = false;
        for t in waiting {
            let ps = &st.plenums[&p.key];
            let next = ps
                .meetings
                .iter()
                .filter(|(_, m)| m.created && !m.close.done && !m.cancelled && !m.skipped)
                .filter(|(_, m)| m.start.is_some_and(|s| s > t.from))
                .min_by_key(|(id, m)| (m.start, id.as_str()))
                .map(|(id, m)| (id.clone(), m.doc_id.clone()));
            let Some((id, doc_id)) = next else {
                continue;
            };
            // gone or archived (it refuses every write): nothing to write onto
            let Some(doc) = self.wiki.doc(&doc_id).await?.filter(|d| !d.archived) else {
                continue;
            };
            let m = meeting(st, p, &id);
            if publication(p, m) < t.publication {
                m.publication = Some(t.publication);
            }
            changed = true;
            let same = |o: &CarriedTopic| o.heading == t.heading && o.from == t.from;
            if page::has_heading(&doc.text, &t.heading) {
                let ps = st.plenums.get_mut(&p.key).expect("read above");
                ps.open_topics.retain(|o| !same(o));
                info!(plenum = %p.key, meeting = %id, "A carried topic is on the next page");
            } else if t.written_to.as_deref() == Some(doc_id.as_str()) {
                // written, and still not seen: the page's topics are not where the bot reads them
                let ps = st.plenums.get_mut(&p.key).expect("read above");
                ps.open_topics.retain(|o| !same(o));
                warn!(plenum = %p.key, meeting = %id, "A carried topic was written onto the next page and is not among its topics there (no \"Topics\" heading?): not written again");
            } else {
                self.add_block(&doc, &t.block).await?;
                let ps = st.plenums.get_mut(&p.key).expect("read above");
                if let Some(o) = ps.open_topics.iter_mut().find(|o| same(o)) {
                    o.written_to = Some(doc_id.clone());
                }
            }
        }
        if changed {
            self.save(st).await?;
        }
        Ok(())
    }

    /// A topic block into a page people may be writing in: in place of the topics' marker
    /// (above it), else of the old chat marker, else above the heading after the topics, else
    /// at the end (under a "Topics" heading if the page has none).
    async fn add_block(&self, doc: &Doc, block: &str) -> Result<()> {
        // at the level the page's topics are written at
        let block = &page::at_level(block, page::topics_level(&doc.text));
        for marker in [page::TOPIC_MARKER, protocol::TOP_MARKER] {
            if doc.text.contains(marker)
                && self
                    .wiki
                    .patch(&doc.id, marker, &format!("{block}\n\n{marker}"))
                    .await?
            {
                return Ok(());
            }
        }
        // above the heading that ends the topics ("Tasks"), so it is read as a topic
        if let Some(end) = page::end_of_topics(&doc.text) {
            if self
                .wiki
                .patch(&doc.id, end, &format!("{block}\n\n{end}"))
                .await?
            {
                return Ok(());
            }
        }
        // a page with topics up to its end: at the end; one without: under a "Topics" of its own
        let text = if page::has_topics(&doc.text) {
            format!("\n\n{block}")
        } else {
            format!("\n\n{}\n\n{block}", page::TOPICS_HEADING)
        };
        self.wiki.append(&doc.id, &text).await
    }

    /// The meeting before `start`: the latest earlier one that is neither cancelled nor
    /// skipped (docs/PLENUM-PAGES.md §4.1); its being over opens the next page.
    fn previous(&self, st: &State, p: &Plenum, start: MeetingKey) -> Option<Meeting> {
        let ps = st.plenums.get(&p.key)?;
        let mut earlier: Vec<Meeting> = ps
            .meetings
            .values()
            .filter(|m| m.start.is_some_and(|s| s < start))
            .cloned()
            .collect();
        for o in &ps.occurrences {
            if o.start < start && !ps.meetings.contains_key(&o.id) {
                earlier.push(Meeting {
                    start: Some(o.start),
                    end: o.end,
                    ..Default::default()
                });
            }
        }
        earlier
            .into_iter()
            .filter(|m| !m.cancelled && !m.skipped)
            .max_by_key(|m| m.start)
    }

    /// A meeting is over for the next page: its minutes closed, or past their closing time.
    fn is_over(&self, p: &Plenum, m: &Meeting, now: DateTime<Utc>) -> bool {
        m.close.done || now >= self.end_of(p, m) + Duration::hours(i64::from(p.close_after_hours))
    }

    /// The local midnight `days` after the day `m` ended (in local days: DST moves nothing).
    fn days_after(&self, p: &Plenum, m: &Meeting, days: u32) -> DateTime<Utc> {
        let day = self.end_of(p, m).with_timezone(&self.tz).date_naive()
            + Duration::days(i64::from(days));
        MeetingKey(day.and_time(chrono::NaiveTime::MIN)).start(self.tz)
    }

    /// When the meeting ends: the calendar's end, else its start and `duration_minutes`.
    fn end_of(&self, p: &Plenum, m: &Meeting) -> DateTime<Utc> {
        let start = m.start.map(|s| s.start(self.tz)).unwrap_or_default();
        match m.end {
            Some(end) if MeetingKey(end).start(self.tz) > start => MeetingKey(end).start(self.tz),
            _ => start + Duration::minutes(i64::from(p.duration_minutes)),
        }
    }

    /// The protocol's title for a meeting starting at `start`: "<Name> YYYY-MM-DD", with the
    /// time when another meeting that day has that title already.
    fn free_title(&self, st: &State, p: &Plenum, id: &str, start: MeetingKey) -> String {
        let title = protocol::title(p, start);
        let ps = st.plenums.get(&p.key);
        let taken = ps.is_some_and(|ps| {
            ps.meetings.iter().any(|(other, m)| {
                other != id
                    && m.created
                    && m.title
                        .as_deref()
                        .is_some_and(|t| t.trim_end_matches(CANCELLED) == title)
            })
        });
        let title = if taken {
            format!("{title} {}", start.0.format("%H:%M"))
        } else {
            title
        };
        let cancelled = ps
            .and_then(|ps| ps.meetings.get(id))
            .is_some_and(|m| m.cancelled);
        if cancelled {
            format!("{title}{CANCELLED}")
        } else {
            title
        }
    }

    /// The room's steps before the close (announcement, reminder, template): one that fails
    /// is logged and reported, and holds up nothing (tried again at the next tick).
    fn room_step(&self, p: &Plenum, key: &str, what: &str, r: Result<()>, report: &mut TickReport) {
        if let Err(e) = r {
            let e = e.context(ROOM);
            warn!(plenum = %p.key, meeting = %key, "{what} (again at the next tick): {e:#}");
            report
                .failed
                .push(format!("{}: meeting {key}: {what}: {e:#}", p.key));
        }
    }

    async fn tick_meeting(
        &self,
        st: &mut State,
        p: &Plenum,
        key: &str,
        now: DateTime<Utc>,
        report: &mut TickReport,
    ) -> Result<()> {
        let (start_key, end) = {
            let m = &st.plenums[&p.key].meetings[key];
            if m.close.done || m.skipped || m.cancelled {
                return Ok(());
            }
            (
                m.start.context("a meeting without a start")?,
                self.end_of(p, m),
            )
        };
        let start = start_key.start(self.tz);
        // In local days, so a DST change in between moves nothing by an hour.
        let prepare_at =
            MeetingKey(start_key.0 - Duration::days(i64::from(p.prepare_days))).start(self.tz);
        {
            let m = &st.plenums[&p.key].meetings[key];
            // a day before, a page opens even while the one before is open (two meetings close
            // together)
            let soon = now + Duration::days(1) >= start;
            let previous = self.previous(st, p, start_key);
            let opens = match (p.page_after_days, &previous) {
                // page_after: `n` days after the meeting before, once it is over
                (Some(n), Some(prev)) => {
                    m.created
                        || soon
                        || (self.is_over(p, prev, now) && now >= self.days_after(p, prev, n))
                }
                // else (and for a first meeting): prepare_days before, once the one before is over
                _ => {
                    now >= prepare_at
                        && (m.created
                            || soon
                            || previous
                                .as_ref()
                                .is_none_or(|prev| self.is_over(p, prev, now)))
                }
            };
            let m = st
                .plenums
                .get_mut(&p.key)
                .and_then(|ps| ps.meetings.get_mut(key))
                .expect("due");
            if !opens {
                // The room knew another date (or that it was cancelled): told now, not only
                // when it is due.
                if m.created && m.announce_again && !m.announce.done {
                    let r = self.announce(st, p, key).await;
                    self.room_step(p, key, "The announcement", r, report);
                }
                return Ok(());
            }
            if !m.created && now >= end {
                // The bot was down for the whole meeting: there is no protocol to close.
                info!(plenum = %p.key, meeting = %key, "Ended before it was prepared, skipped");
                m.skipped = true;
                return Ok(());
            }
        }
        self.prepare(st, p, key).await?;
        let r = self.announce(st, p, key).await;
        self.room_step(p, key, "The announcement", r, report);
        if p.remind_minutes > 0 {
            let remind_at = start - Duration::minutes(i64::from(p.remind_minutes));
            if now >= remind_at && now < end {
                let r = self.remind(st, p, key, now >= start).await;
                self.room_step(p, key, "The reminder", r, report);
            }
        }
        // the fill-in template for chat minutes, by itself right after the reminder
        let template_at = start - Duration::minutes(i64::from(p.remind_minutes));
        if self.minutes.from_chat && self.minutes.template && now >= template_at && now < end {
            let r = self.post_template(st, p, key).await;
            self.room_step(p, key, "The chat template", r, report);
        }
        let requested = st.plenums[&p.key].meetings[key].close.requested;
        let close_at = end + Duration::hours(i64::from(p.close_after_hours));
        // chat minutes close the meeting once it is over and they have been quiet for an hour,
        // at the usual closing time too (docs/CHAT-MINUTES.md)
        let chat = self.chat_minutes_of(st, p, key);
        let filed = chat.is_some();
        let due = match &chat {
            Some(f) => now >= end && f.changed_at.is_none_or(|at| now - at >= chat_flow::QUIET),
            None => now >= close_at,
        };
        if requested || due {
            if !requested
                && !filed
                && self
                    .waits_for_minutes(st, p, key, end, close_at, now)
                    .await?
            {
                return self.nudge(st, p, key, end, now).await.context(ROOM);
            }
            self.close(st, p, key, now).await?;
        }
        Ok(())
    }

    /// The plenum's area, found or created again (also when someone deleted a part): the
    /// collection with its access and group, the template, the decision list, the rules, the
    /// protocols document and the overview. `(collection, template text, decisions doc)`.
    async fn setup(&self, st: &mut State, p: &Plenum) -> Result<(String, String, Doc)> {
        // Looked up every time (a protocol is prepared rarely): a cached ID of a deleted
        // collection would fail forever. The known one is renamed when the name changed.
        let known = st
            .plenums
            .get(&p.key)
            .and_then(|ps| ps.collection_id.clone());
        let collection = self
            .wiki
            .ensure_collection(
                known.as_deref(),
                &p.collection,
                p.access,
                p.group.as_deref(),
            )
            .await?;
        // Kept before the group is granted, which may fail: the next try finds it by ID.
        let ps = st.plenums.entry(p.key.clone()).or_default();
        if ps.collection_id.as_deref() != Some(collection.as_str()) {
            ps.pinned = None; // another collection: pinned anew
        }
        ps.collection_id = Some(collection.clone());
        self.save(st).await?;
        if let (Some(group), true) = (&p.group, p.access != Access::House) {
            if !self.wiki.grant_group(&collection, group).await? {
                warn!(plenum = %p.key, %group, "The wiki has no such group yet (outline-roles makes it): only its admins write here for now");
            }
        }
        // Each ID is kept as soon as it is known: when a later call fails (Outline's rate
        // limit, seen 2026-10-22), the next try must not make the same document again.
        let ps = st.plenums.entry(p.key.clone()).or_default();
        let rules = self
            .ensure_doc(
                &collection,
                &p.rules_title(),
                &protocol::rules_doc_text(p),
                &[],
                ps.rules_doc_id.as_deref(),
                &mut ps.written,
            )
            .await?;
        ps.urls.insert("rules".into(), rules.url);
        ps.rules_doc_id = Some(rules.id);
        let protocols = self
            .ensure_doc(
                &collection,
                &p.protocols_title(),
                &protocol::protocols_doc_text(p),
                &[],
                ps.protocols_doc_id.as_deref(),
                &mut ps.written,
            )
            .await?;
        ps.urls.insert("protocols".into(), protocols.url);
        ps.protocols_doc_id = Some(protocols.id);
        let example = self
            .ensure_doc(
                &collection,
                &p.example_title(),
                &protocol::example_doc_text(p),
                &former::examples(p),
                ps.example_doc_id.as_deref(),
                &mut ps.written,
            )
            .await?;
        ps.urls.insert("example".into(), example.url);
        ps.example_doc_id = Some(example.id);
        let overview = self
            .ensure_doc(
                &collection,
                &p.overview_title(),
                "",
                &[],
                ps.overview_doc_id.as_deref(),
                &mut ps.written,
            )
            .await?;
        if ps.overview_doc_id.as_deref() != Some(overview.id.as_str()) {
            ps.overview_text = None; // a new overview document: written again
        }
        ps.urls.insert("overview".into(), overview.url);
        ps.overview_doc_id = Some(overview.id);
        let template = self
            .ensure_doc(
                &collection,
                &p.template_title(),
                protocol::DEFAULT_TEMPLATE,
                &former::templates(),
                ps.template_doc_id.as_deref(),
                &mut ps.written,
            )
            .await?;
        ps.template_doc_id = Some(template.id.clone());
        ps.urls.insert("template".into(), template.url.clone());
        let decisions = self
            .ensure_doc(
                &collection,
                &p.decisions_title(),
                &protocol::decisions_doc_text(p),
                &[],
                ps.decisions_doc_id.as_deref(),
                &mut ps.written,
            )
            .await?;
        ps.decisions_doc_id = Some(decisions.id.clone());
        ps.urls.insert("decisions".into(), decisions.url.clone());
        if self.minutes.from_chat {
            let chat_template = self
                .ensure_doc(
                    &collection,
                    &p.chat_template_title(),
                    &protocol::chat_template_doc_text(),
                    &[],
                    ps.chat_template_doc_id.as_deref(),
                    &mut ps.written,
                )
                .await?;
            ps.chat_template_doc_id = Some(chat_template.id);
            ps.urls.insert("chat_template".into(), chat_template.url);
        }
        Ok((collection, template.text, decisions))
    }

    /// The document `known` (if it still exists and is in the collection), else the one with
    /// `title`, else a new one. A known one with another title (the plenum's name or the
    /// bot's language changed) gets `title`. One that still has the bot's text gets `text`
    /// (a better explanation reaches every area): nobody changed it since the bot made it,
    /// it has the text the bot last wrote (`written`), or one the bot wrote in an earlier
    /// version (`earlier`). Empty `text`: the bot writes the document elsewhere.
    async fn ensure_doc(
        &self,
        collection: &str,
        title: &str,
        text: &str,
        earlier: &[String],
        known: Option<&str>,
        written: &mut BTreeMap<String, u64>,
    ) -> Result<Doc> {
        let mut found = None;
        if let Some(id) = known {
            if let Some(d) = self.wiki.doc(id).await? {
                // an archived one refuses every write: as if it were gone
                if !d.archived && d.collection_id.as_deref().is_none_or(|c| c == collection) {
                    found = Some(d);
                }
            }
        }
        if found.is_none() {
            found = self.wiki.find_doc(collection, title).await?;
        }
        let Some(mut d) = found else {
            info!(%title, "Creating the document");
            let d = self
                .wiki
                .create_doc(
                    &uuid::Uuid::new_v4().to_string(),
                    collection,
                    None,
                    title,
                    text,
                )
                .await?;
            if !text.is_empty() {
                written.insert(d.id.clone(), former::fingerprint(&d.text));
            }
            return Ok(d);
        };
        if !text.is_empty() {
            let has = former::fingerprint(&d.text);
            let bots = d.untouched
                || written.get(&d.id) == Some(&has)
                || earlier.iter().any(|t| former::fingerprint(t) == has);
            if bots && has != former::fingerprint(text) {
                match self.wiki.replace(&d.id, text).await {
                    Ok(()) => {
                        info!(%title, "The bot's text of a document nobody changed, renewed");
                        d.text = text.to_owned();
                    }
                    // the old text stays (an archived document: Outline 403); tried again
                    // the next time
                    Err(e) => warn!(%title, "Renewing the bot's text: {e:#}"),
                }
            }
            if bots {
                written.insert(d.id.clone(), former::fingerprint(&d.text));
            }
        }
        if d.title != title {
            info!(from = %d.title, to = %title, "Renaming the document");
            self.wiki.rename(&d.id, title).await?;
            d.title = title.to_owned();
        }
        Ok(d)
    }

    async fn prepare(&self, st: &mut State, p: &Plenum, key: &str) -> Result<()> {
        if st.plenums[&p.key]
            .meetings
            .get(key)
            .is_some_and(|m| m.created)
        {
            return Ok(());
        }
        let (collection, template, _) = self.setup(st, p).await?;
        let start = st.plenums[&p.key].meetings[key]
            .start
            .context("a meeting without a start")?;
        // Worked out anew while there is no protocol: the meeting may have moved since a
        // failed try (the document is found by its ID, not its title).
        let title = self.free_title(st, p, key, start);
        let ps = st.plenums.get_mut(&p.key).expect("set up");
        let m = ps.meetings.get_mut(key).expect("due");
        m.title = Some(title.clone());
        let doc_id = m.doc_id.clone();
        // Saved before the call: after a crash the same ID is looked up instead of a second
        // protocol being created.
        self.save(st).await?;
        let tops = st.plenums[&p.key].pending_tops.clone();
        let doc = match self.wiki.doc(&doc_id).await? {
            // Created before a restart: items sent since then go in like any chat item.
            Some(d) => {
                for top in &tops {
                    if self.add_top_to(&doc_id, top).await?.is_none() {
                        anyhow::bail!("the protocol vanished while it was being prepared");
                    }
                }
                d
            }
            None => {
                let ps = &st.plenums[&p.key];
                let mut text = protocol::render_template(&template, p, start, &ps.open_tasks);
                let mut inserted: Vec<(String, MeetingKey)> = Vec::new();
                let unknown = protocol::placeholders(&text);
                if !unknown.is_empty() {
                    warn!(plenum = %p.key, placeholders = %unknown.join(" "), "The template has placeholders the bot does not know: left as they are");
                }
                if page::has_topics(&text) {
                    // topics carried from earlier meetings first, then those from the chat
                    // each into the first page after its meeting: not when an earlier one is open
                    // (two meetings at one time: the one with the smaller ID comes first)
                    let open_before = |from: MeetingKey| {
                        ps.meetings.iter().any(|(id, m)| {
                            m.created
                                && !m.close.done
                                && !m.cancelled
                                && !m.skipped
                                && m.start
                                    .is_some_and(|s| s > from && (s, id.as_str()) < (start, key))
                        })
                    };
                    let mut stricter = None;
                    for t in ps
                        .open_topics
                        .iter()
                        .filter(|t| t.from < start && !open_before(t.from))
                    {
                        text = page::insert_block(&text, &t.block);
                        stricter = stricter.max(Some(t.publication));
                        inserted.push((t.heading.clone(), t.from));
                    }
                    for top in &tops {
                        text = page::insert_block(&text, &page::topic_block(top));
                    }
                    let m = meeting(st, p, key);
                    if stricter > Some(publication(p, m)) {
                        m.publication = stricter;
                    }
                } else {
                    for top in &tops {
                        text = protocol::insert_top(&text, &protocol::top_line(top));
                    }
                }
                let ps = &st.plenums[&p.key];
                let parent = ps.protocols_doc_id.clone();
                info!(plenum = %p.key, meeting = %key, "Creating the protocol");
                let d = self
                    .wiki
                    .create_doc(&doc_id, &collection, parent.as_deref(), &title, &text)
                    .await?;
                // in the page's text from the start: they wait no more
                let ps = st.plenums.get_mut(&p.key).expect("set up");
                (ps.open_topics).retain(|t| !inserted.contains(&(t.heading.clone(), t.from)));
                d
            }
        };
        let ps = st.plenums.get_mut(&p.key).expect("set up");
        ps.pending_tops.clear();
        let m = ps.meetings.get_mut(key).expect("inserted");
        m.created = true;
        m.url = Some(doc.url);
        info!(plenum = %p.key, meeting = %key, tops = tops.len(), "Protocol ready");
        self.save(st).await?;
        Ok(())
    }

    /// A chat item into a page made already: a topic block on a page written in topics, an
    /// agenda line on one of the old template. None: the page is gone.
    async fn add_top_to(&self, doc_id: &str, top: &Top) -> Result<Option<()>> {
        let Some(doc) = self.wiki.doc(doc_id).await? else {
            return Ok(None);
        };
        if !page::has_topics(&doc.text) {
            return self.add_lines(doc_id, &[protocol::top_line(top)]).await;
        }
        let block = page::topic_block(top);
        // after a restart the same item is not added twice (its heading and its author)
        let head: String = block.split("\n\n").take(2).collect::<Vec<_>>().join("\n\n");
        if !protocol::contains_line(&doc.text, &head) {
            self.add_block(&doc, &block).await?;
        }
        Ok(Some(()))
    }

    /// Agenda lines into a protocol people may be writing in: each in place of the marker
    /// (Outline's patch touches nothing else), without a marker appended under
    /// [`protocol::CHAT_ITEMS_HEADING`]. Lines already in it are left out. None: the
    /// protocol is gone.
    async fn add_lines(&self, doc_id: &str, lines: &[String]) -> Result<Option<()>> {
        let Some(doc) = self.wiki.doc(doc_id).await? else {
            return Ok(None);
        };
        let mut heading = protocol::contains_line(&doc.text, protocol::CHAT_ITEMS_HEADING);
        let marker = doc
            .text
            .contains(protocol::TOP_MARKER)
            .then_some(protocol::TOP_MARKER);
        for line in lines {
            if protocol::contains_line(&doc.text, line) {
                continue;
            }
            if let Some(marker) = marker {
                if self
                    .wiki
                    .patch(doc_id, marker, &format!("{line}\n\n{marker}"))
                    .await?
                {
                    continue;
                }
            }
            let text = if heading {
                format!("\n\n{line}")
            } else {
                format!("\n\n{}\n\n{line}", protocol::CHAT_ITEMS_HEADING)
            };
            self.wiki.append(doc_id, &text).await?;
            heading = true;
        }
        Ok(Some(()))
    }

    fn link_of(&self, m: &Meeting) -> String {
        m.url
            .as_deref()
            .map(|u| self.wiki.link(u))
            .unwrap_or_default()
    }

    /// The link message when the page is open; after a move or a return: a new one (`all`) or
    /// the old one edited (`quiet`).
    async fn announce(&self, st: &mut State, p: &Plenum, key: &str) -> Result<()> {
        let m = meeting(st, p, key);
        if m.announce.done {
            return Ok(());
        }
        let link = self.link_of(m);
        let start = m.start.context("a meeting without a start")?;
        let shared = publication(p, m);
        let again = m.announce_again;
        let text = protocol::announcement(p, start, &link, m.moved_from, shared);
        let has_link = meeting(st, p, key).link.is_some();
        if again && !sends(p.messages, Notice::Moved) && has_link {
            self.edit_link(st, p, key, &text).await?;
        } else {
            // quiet, but the link message is an older image's (not to be edited): the link anew
            let notice = if again && sends(p.messages, Notice::Moved) {
                Notice::Moved
            } else {
                Notice::Link
            };
            let txn = meeting(st, p, key).announce.txn();
            self.save(st).await?;
            let event = self.chat.post(&p.room, &text, notice, &txn).await?;
            meeting(st, p, key).link = Some(LinkMessage {
                event,
                text,
                edits: 0,
            });
        }
        let m = meeting(st, p, key);
        m.announce.done = true;
        m.announce_again = false;
        m.moved_from = None;
        self.save(st).await?;
        Ok(())
    }

    async fn remind(&self, st: &mut State, p: &Plenum, key: &str, started: bool) -> Result<()> {
        let m = meeting(st, p, key);
        if m.remind.done {
            return Ok(());
        }
        if !sends(p.messages, Notice::Reminder) {
            // left out counts as done: a switch to `all` later sends nothing stale
            m.remind.done = true;
            return self.save(st).await;
        }
        let txn = m.remind.txn();
        let link = self.link_of(m);
        let start = m.start.context("a meeting without a start")?;
        let shared = publication(p, m);
        self.save(st).await?;
        self.chat
            .send(
                &p.room,
                &protocol::reminder(p, start, &link, started, shared),
                Notice::Reminder,
                &txn,
            )
            .await?;
        meeting(st, p, key).remind.done = true;
        self.save(st).await?;
        Ok(())
    }

    async fn close(&self, st: &mut State, p: &Plenum, key: &str, now: DateTime<Utc>) -> Result<()> {
        let (doc_id, link, start, title) = {
            let m = meeting(st, p, key);
            let start = m.start.context("a meeting without a start")?;
            let title = m.title.clone().unwrap_or_else(|| protocol::title(p, start));
            (m.doc_id.clone(), self.link_of(m), start, title)
        };
        let Some(doc) = self.wiki.doc(&doc_id).await? else {
            warn!(plenum = %p.key, meeting = %key, "The protocol was deleted; closed without it");
            meeting(st, p, key).close.done = true;
            // its chat minutes reach the lists all the same (applied as after a close)
            if let Some(f) =
                (st.minutes.plenums.get_mut(&p.key)).and_then(|pm| pm.filings.get_mut(key))
            {
                f.pending = true;
            }
            self.save(st).await?;
            return Ok(());
        };
        let mut outcome = protocol::extract(&doc.text);
        // chat minutes: their decisions and tasks too (docs/CHAT-MINUTES.md)
        let chat = self.chat_minutes_of(st, p, key);
        let closed_tasks = if self.minutes.from_chat {
            self.merge_chat(st, p, &mut outcome, chat.as_ref(), start)
        } else {
            Vec::new()
        };
        // a later page open already: what this close resolves is closed for it too
        let open_until = (self.minutes.from_chat)
            .then(|| self.latest_open_page(st, p, Some(key)))
            .flatten();
        // Read at every try: a change in the chat while a step fails reaches the next one.
        let shared = publication(p, meeting(st, p, key));
        // What the next protocol and the overview carry on with (each close sets it anew,
        // so a repeated close changes nothing).
        {
            let ps = st.plenums.entry(p.key.clone()).or_default();
            // Tasks of minutes kept out of the chat stay out of it when they come along.
            if shared != Publication::Full {
                for task in &outcome.tasks {
                    if !ps.withheld_tasks.contains(task) {
                        ps.withheld_tasks.push(task.clone());
                    }
                }
            }
            let date = start.date();
            let carried = |text: &String| Carried {
                text: text.clone(),
                date,
                link: link.clone(),
            };
            // The newest meeting's open tasks are the ones that go on.
            let mut resolved = closed_tasks;
            if ps.open_tasks_from.is_none_or(|from| from <= start) {
                // tasks of a later day (chat minutes filed by their day) stay: this page
                // never had them
                let later: Vec<Carried> = (ps.open_tasks.iter())
                    .filter(|t| t.date > date && !outcome.tasks.contains(&t.text))
                    .cloned()
                    .collect();
                // open before, and not any more after this meeting (ticked on its page)
                resolved.extend(
                    (ps.open_tasks.iter())
                        .filter(|t| t.date <= date)
                        .filter(|t| {
                            !outcome
                                .tasks
                                .iter()
                                .any(|o| crate::minutes::same_task(o, &t.text))
                        })
                        .map(|t| t.text.clone()),
                );
                ps.open_tasks = outcome.tasks.iter().map(carried).collect();
                ps.open_tasks.extend(later);
                ps.open_tasks_from = Some(start);
            }
            // By the protocol: two meetings on one day keep their decisions apart.
            ps.decisions.retain(|d| d.link != link);
            ps.decisions.extend(outcome.decisions.iter().map(carried));
            ps.decisions.sort_by_key(|d| d.date);
            if let Some(until) = open_until {
                chat_flow::remember_done(ps, resolved, until);
            }
        }
        if !meeting(st, p, key).close.tasks_carried {
            self.carry_tasks_on(st, p, start).await?;
            meeting(st, p, key).close.tasks_carried = true;
            self.save(st).await?;
        }
        // the topics not reached wait for the next page (carry_topics_on puts them there)
        let topics = page::topics(&doc.text);
        if !meeting(st, p, key).close.topics_read {
            // with chat minutes only what they postponed
            let carried: Vec<page::Topic> = topics
                .iter()
                .filter(|t| t.reading.carried())
                .filter(|t| {
                    (chat.as_ref()).is_none_or(|f| page::postponed_names(&f.read.postponed, t))
                })
                .cloned()
                .collect();
            self.keep_topics(st, p, &carried, start, &link, shared);
            if let Some(f) = &chat {
                self.keep_postponed(st, p, &f.read.postponed, &topics, start, &link, shared);
            }
            meeting(st, p, key).close.topics_read = true;
            self.save(st).await?;
        }
        // the result box at the page's top, before the PDF; written, then seen at a later tick
        // (an API edit can be lost in a race with a browser's save)
        if !meeting(st, p, key).close.result_box {
            let c = &mut meeting(st, p, key).close;
            if page::has_box(&doc.text) || !doc.text.contains(page::RESULT_MARKER) {
                c.result_box = true;
            } else if c.box_attempts >= BOX_ATTEMPTS {
                warn!(plenum = %p.key, meeting = %key, "The result box did not stay in the page; closed without it");
                c.result_box = true;
            } else {
                c.box_attempts += 1;
                self.save(st).await?;
                let text = match &chat {
                    Some(f) => {
                        let title = f.title.clone().unwrap_or_default();
                        let copy = f
                            .url
                            .as_deref()
                            .map(|u| self.wiki.link(u))
                            .unwrap_or_default();
                        let as_of = crate::minutes::when(now, self.tz);
                        let with = page::ChatBox {
                            title: &title,
                            link: &copy,
                            as_of: &as_of,
                            postponed: &f.read.postponed,
                        };
                        page::result_box_with(
                            &outcome.decisions,
                            &topics,
                            &outcome.tasks,
                            Some(&with),
                        )
                    }
                    None => page::result_box(&outcome.decisions, &topics, &outcome.tasks),
                };
                self.wiki
                    .patch(&doc_id, page::RESULT_MARKER, &format!("\n\n{text}\n\n"))
                    .await?;
                info!(plenum = %p.key, meeting = %key, "Result box written; the close goes on at the next tick");
                return Ok(());
            }
            self.save(st).await?;
        }

        // 1. the decisions into the plenum's list (found or created again)
        let mut decisions_link = None;
        if !outcome.decisions.is_empty() {
            let (_, _, decisions) = self.setup(st, p).await?;
            decisions_link = Some(self.wiki.link(&decisions.url));
            if !meeting(st, p, key).close.decisions_saved {
                // After a crash between the append and the save, the block is there already
                // (its heading: a link to the page inside another block is no such block).
                if !decisions.text.contains(&format!("[{title}]({link})")) {
                    let block = protocol::decisions_block(&title, &link, &outcome.decisions);
                    self.wiki
                        .append(&decisions.id, &format!("\n\n{block}"))
                        .await?;
                }
                meeting(st, p, key).close.decisions_saved = true;
                self.save(st).await?;
            }
        }

        // 2. the PDF, attached to the protocol and linked in it, then posted in the room (with
        // chat minutes: the page followed by their copy, and nothing into the room)
        let pdf_doc = match &chat {
            Some(f) => {
                let copy = match self.wiki.doc(&f.doc_id).await? {
                    Some(d) => d.text,
                    None => String::new(),
                };
                Doc {
                    text: chat_flow::pdf_source(&doc.text, &copy, now, self.tz),
                    ..doc.clone()
                }
            }
            None => doc.clone(),
        };
        // `full`, minutes written on the page: they go into the room as one message (CHAT-MINUTES.md §8),
        // the PDF only into the wiki; too long a message: the summary and the PDF, as before
        let minutes_message = if self.minutes.from_chat
            && chat.is_none()
            && shared == Publication::Full
            && sends(p.messages, Notice::Summary)
        {
            let withheld = &st.plenums[&p.key].withheld_tasks;
            let shown = protocol::Outcome {
                decisions: outcome.decisions.clone(),
                tasks: (outcome.tasks.iter())
                    .filter(|t| protocol::may_share_task(t, withheld))
                    .cloned()
                    .collect(),
            };
            let people = page::people(&doc.text);
            protocol::minutes_message(p, start, &link, &people, &topics, &shown, withheld)
        } else {
            None
        };
        if self.pdf.enabled && !meeting(st, p, key).close.pdf_failed {
            if let Err(e) = self.attach_pdf(st, p, key, &pdf_doc, &title, now).await {
                let c = &mut meeting(st, p, key).close;
                c.pdf_attempts += 1;
                if c.pdf_attempts < PDF_ATTEMPTS {
                    self.save(st).await?;
                    return Err(e.context("PDF"));
                }
                error!(plenum = %p.key, meeting = %key, "PDF given up after {} attempts: {e:#}", c.pdf_attempts);
                c.pdf_failed = true;
                self.save(st).await?;
            }
        }
        let c = &meeting(st, p, key).close;
        if self.pdf.post_to_room
            && chat.is_none()
            && minutes_message.is_none()
            && shared == Publication::Full
            && sends(p.messages, Notice::Pdf)
            && c.pdf_url.is_some()
            && !c.pdf_room.done
            && !c.pdf_room_failed
        {
            if let Err(e) = self.post_pdf(st, p, key, &doc, &title, now).await {
                let c = &mut meeting(st, p, key).close;
                c.pdf_room_attempts += 1;
                if c.pdf_room_attempts < PDF_ATTEMPTS {
                    self.save(st).await?;
                    return Err(e.context("PDF into the room"));
                }
                error!(plenum = %p.key, meeting = %key, "Posting the PDF given up: {e:#}");
                c.pdf_room_failed = true;
                self.save(st).await?;
            }
        }

        // 3. the summary
        let m = meeting(st, p, key);
        if !m.close.summary.done {
            let txn = m.close.summary.txn();
            let note = if m.close.pdf_failed {
                PdfNote::Failed
            } else if m.close.pdf_room_failed {
                PdfNote::OnlyInWiki
            } else {
                PdfNote::Fine
            };
            self.save(st).await?;
            if !sends(p.messages, Notice::Summary) {
                // quiet: nothing after the meeting
            } else if chat.is_some() {
                // the minutes are in the room already
            } else if let Some(text) = &minutes_message {
                let (text, users) = protocol::for_matrix(text, |name| self.account_of(name));
                let event = self
                    .chat
                    .send_mentioning(&p.room, &text, &users, Notice::Summary, &txn)
                    .await
                    .context(ROOM)?;
                st.minutes
                    .plenums
                    .entry(p.key.clone())
                    .or_default()
                    .wiki_message = Some(crate::state::WikiMessage {
                    day: start.date(),
                    event,
                });
            } else if shared == Publication::Full {
                let withheld = &st.plenums[&p.key].withheld_tasks;
                let shown = protocol::Outcome {
                    decisions: outcome.decisions.clone(),
                    tasks: (outcome.tasks.iter())
                        .filter(|t| protocol::may_share_task(t, withheld))
                        .cloned()
                        .collect(),
                };
                let text =
                    protocol::summary(p, start, &link, &shown, decisions_link.as_deref(), note);
                // who a task or a decision mentions in the wiki is mentioned in the chat too
                let (text, users) = protocol::for_matrix(&text, |name| self.account_of(name));
                self.chat
                    .send_mentioning(&p.room, &text, &users, Notice::Summary, &txn)
                    .await
                    .context(ROOM)?;
            } else {
                let text = protocol::closed_note(p, start, &link, shared, note);
                self.chat
                    .send(&p.room, &text, Notice::Summary, &txn)
                    .await
                    .context(ROOM)?;
            }
            meeting(st, p, key).close.summary.done = true;
        }
        if let Some(f) = &chat {
            self.closed_with_chat(st, p, key, &doc, f, &link).await?;
        } else {
            self.shorten_template(st, p, key, false)
                .await
                .context(ROOM)?;
        }
        meeting(st, p, key).close.done = true;
        if minutes_message.is_some() {
            self.save(st).await?;
            self.sync_pin(st, p).await;
        }
        info!(plenum = %p.key, meeting = %key, decisions = outcome.decisions.len(), publication = shared.word(), "Protocol closed");
        self.save(st).await?;
        Ok(())
    }

    /// The open tasks into the next protocol that is made already (meetings close together:
    /// it was prepared before this one closed). Only the tasks not in it yet, so a repeated
    /// close adds nothing.
    async fn carry_tasks_on(&self, st: &mut State, p: &Plenum, after: MeetingKey) -> Result<()> {
        let ps = &st.plenums[&p.key];
        if ps.open_tasks_from != Some(after) || ps.open_tasks.is_empty() {
            return Ok(());
        }
        let tasks = ps.open_tasks.clone();
        self.tasks_onto_next_page(st, p, after, &tasks).await
    }

    /// `tasks` as open checklist items on the first open page after `after`, each only if it
    /// is not there yet. Without such a page nothing happens: the next page takes the open
    /// tasks when it is made.
    async fn tasks_onto_next_page(
        &self,
        st: &State,
        p: &Plenum,
        after: MeetingKey,
        tasks: &[Carried],
    ) -> Result<()> {
        if tasks.is_empty() {
            return Ok(());
        }
        let next = (st.plenums.get(&p.key))
            .into_iter()
            .flat_map(|ps| ps.meetings.iter())
            .filter(|(_, m)| m.created && !m.close.done && !m.cancelled && !m.skipped)
            .filter(|(_, m)| m.start.is_some_and(|s| s > after))
            .min_by_key(|(id, m)| (m.start, id.as_str()))
            .map(|(_, m)| m);
        let Some(next) = next else {
            return Ok(());
        };
        // gone or archived (it refuses every write): the tasks stay in the state
        let Some(doc) = self.wiki.doc(&next.doc_id).await?.filter(|d| !d.archived) else {
            return Ok(());
        };
        // ticked there already (with or without its "(since …)"): there
        let ticked: Vec<&str> = (doc.text.lines())
            .filter_map(|l| match protocol::strip_list_marker(l.trim()) {
                (Some(true), rest) => Some(rest),
                _ => None,
            })
            .collect();
        let block = protocol::open_tasks_block(tasks);
        let missing: Vec<&str> = block
            .lines()
            .filter(|l| l.starts_with("- [ ]") && !protocol::contains_line(&doc.text, l))
            .filter(|l| {
                let task = l.trim_start_matches("- [ ]").trim();
                !ticked.iter().any(|t| crate::minutes::same_task(t, task))
            })
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        let heading = if protocol::contains_line(&doc.text, protocol::OPEN_TASKS_HEADING) {
            String::new()
        } else {
            format!("{}\n\n", protocol::OPEN_TASKS_HEADING)
        };
        self.wiki
            .append(&doc.id, &format!("\n\n{heading}{}", missing.join("\n")))
            .await?;
        info!(plenum = %p.key, tasks = missing.len(), "Open tasks into the next minutes, made already");
        Ok(())
    }

    fn render_pdf(&self, text: &str, title: &str, now: DateTime<Utc>) -> Result<Vec<u8>> {
        let stand = format!(
            "Minutes from the wiki, as of {}",
            now.with_timezone(&self.tz).format("%-d %b %Y %H:%M")
        );
        crate::pdf::render(
            title,
            &stand,
            text,
            std::path::Path::new(&self.pdf.font_dir),
        )
    }

    /// The PDF attached to the protocol and a link to it at the end (each once).
    async fn attach_pdf(
        &self,
        st: &mut State,
        p: &Plenum,
        key: &str,
        doc: &Doc,
        title: &str,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let file = format!("{title}.pdf");
        if meeting(st, p, key).close.pdf_url.is_none() {
            let pdf = self.render_pdf(&doc.text, title, now)?;
            let url = self
                .wiki
                .attach(&doc.id, &file, "application/pdf", pdf)
                .await?;
            meeting(st, p, key).close.pdf_url = Some(url);
            self.save(st).await?;
        }
        let c = &meeting(st, p, key).close;
        if !c.pdf_linked {
            let url = c.pdf_url.clone().expect("attached");
            if !doc.text.contains(&url) {
                // A paragraph with an attachment link becomes a file card in Outline, which
                // drops any text before the link: the label is a paragraph of its own.
                self.wiki
                    .append(
                        &doc.id,
                        &format!("\n\n---\n\nThe minutes as a PDF:\n\n[{file}]({url})"),
                    )
                    .await?;
            }
            meeting(st, p, key).close.pdf_linked = true;
            self.save(st).await?;
        }
        Ok(())
    }

    /// The PDF as a file in the plenum's room (once), without the tasks that came along from
    /// minutes kept out of the chat (the wiki's PDF has them).
    async fn post_pdf(
        &self,
        st: &mut State,
        p: &Plenum,
        key: &str,
        doc: &Doc,
        title: &str,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let txn = meeting(st, p, key).close.pdf_room.txn();
        self.save(st).await?;
        let text = protocol::without_withheld(&doc.text, &st.plenums[&p.key].withheld_tasks);
        let pdf = self.render_pdf(&text, title, now)?;
        self.chat
            .send_file(&p.room, &format!("{title}.pdf"), pdf, Notice::Pdf, &txn)
            .await?;
        meeting(st, p, key).close.pdf_room.done = true;
        self.save(st).await?;
        Ok(())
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
            _ => {}
        }
        let mut st = self.state.lock().await;
        let answer = match cmd {
            Command::Help => help(),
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
            Command::Members | Command::ConfirmRemovals { .. } => {
                unreachable!("answered above")
            }
        };
        self.save_or_log(&st).await;
        drop(st);
        [answer].into_iter().filter(|a| !a.is_empty()).collect()
    }

    /// The plenum a settings command is for: in its room by the key or alone, in an admin's
    /// direct chat by its key.
    fn pick_for_settings<'a>(
        &'a self,
        room: &RoomId,
        key: Option<&str>,
        scope: Scope,
    ) -> Result<&'a Plenum, String> {
        if scope == Scope::AdminDm && self.plenums_in(room).is_empty() {
            return match key {
                Some(k) => self
                    .plenums
                    .iter()
                    .find(|p| p.key == k)
                    .ok_or_else(|| format!("There is no plenum “{k}”.")),
                None => Err("Which plenum? Add its key: `!plenum settings house`.".to_owned()),
            };
        }
        self.pick(room, key)
    }

    fn key_hint(&self, p: &Plenum, room: &RoomId) -> String {
        if self.plenums_in(room).len() == 1 && p.room == room {
            String::new()
        } else {
            format!("{} ", p.key)
        }
    }

    /// `!plenum settings`.
    fn settings_text(&self, st: &State, p: &Plenum, user: &UserId, room: &RoomId) -> String {
        let empty = plenum_settings::RoomSettings::default();
        let own = st.settings.plenums.get(&p.key).unwrap_or(&empty);
        plenum_settings::describe(p, own, self.may_organize(p, user), &self.key_hint(p, room))
    }

    /// `!plenum set <name> <value>` (`value` None: reset). The answer says what changed; a
    /// change from somewhere else is said in the plenum's room too (with `messages all`).
    #[allow(clippy::too_many_arguments)]
    async fn change_setting(
        &self,
        st: &mut State,
        p: &Plenum,
        sender: &Sender,
        room: &RoomId,
        name: &str,
        value: Option<&str>,
        now: DateTime<Utc>,
    ) -> String {
        if !plenum_settings::is_setting(name) {
            return plenum_settings::normalize(name, "").unwrap_err();
        }
        if !self.may_organize(p, &sender.id) {
            return "⛔ Only the plenum's organizers (or a bot admin) may change its settings."
                .to_owned();
        }
        if let Some(why) = plenum_settings::refused(p) {
            return why;
        }
        let value = match value {
            Some(raw) => match plenum_settings::normalize(name, raw) {
                Ok(v) => Some(v),
                Err(why) => return why,
            },
            None => None,
        };
        let admin = self.admins.contains(&sender.id);
        let own = st.settings.plenums.entry(p.key.clone()).or_default();
        if !own.may_change(sender.id.as_str(), admin, now) {
            return format!(
                "⏳ That is enough changes for today ({} per person, {} per plenum); more tomorrow, please.",
                plenum_settings::PER_PERSON_A_DAY,
                plenum_settings::PER_PLENUM_A_DAY
            );
        }
        let before_values = own.values.clone();
        let before = plenum_settings::current(p, &own.values, name);
        match &value {
            Some(v) => {
                own.values.insert(name.to_owned(), v.clone());
            }
            None => {
                own.values.remove(name);
            }
        }
        let after = plenum_settings::current(p, &own.values, name);
        if before == after {
            own.values = before_values;
            return format!("`{name}` is **{after}** already.");
        }
        own.changes.push(plenum_settings::Change {
            by: sender.name.clone(),
            by_user: sender.id.to_string(),
            name: name.to_owned(),
            from: before.clone(),
            to: after.clone(),
            at: now,
        });
        if let Err(e) = self.save(st).await {
            error!("{e:#}");
            // undone: what is not saved must not seem changed
            let own = st.settings.plenums.entry(p.key.clone()).or_default();
            own.changes.pop();
            own.values = before_values;
            // settings.json may have been written before state.json failed
            if let Err(e) = self.save(st).await {
                error!("Undoing a setting that could not be saved: {e:#}");
            }
            return "⚠️ The setting could not be saved just now. Please try again.".to_owned();
        }
        info!(plenum = %p.key, setting = name, from = %before, to = %after, "Setting changed");
        let said = format!(
            "{}{}. `!plenum settings` shows them all.",
            plenum_settings::change_text(p, &sender.name, name, &before, &after),
            if value.is_none() {
                " (the default again)"
            } else {
                ""
            }
        );
        // changed elsewhere (an admin's direct chat): the room hears it, unless it is quiet
        // (before the change or after it)
        let now_p = self.effective(st, p);
        let was_p = plenum_settings::apply(p, &before_values);
        if room != p.room
            && sends(now_p.messages, Notice::Setting)
            && sends(was_p.messages, Notice::Setting)
        {
            let txn = format!("plenum-setting-{}", uuid::Uuid::new_v4());
            if let Err(e) = self.chat.send(&p.room, &said, Notice::Setting, &txn).await {
                warn!(plenum = %p.key, "Telling the room about a setting: {e:#}");
            }
        }
        said
    }

    /// The next meeting that is not closed yet, from now on (one that runs counts).
    fn next_meeting(
        &self,
        st: &mut State,
        p: &Plenum,
        now: DateTime<Utc>,
    ) -> Option<(String, MeetingKey)> {
        self.upcoming(st, p, now, 1).into_iter().next()
    }

    /// The meeting `!minutes done` means: the latest one that has started and is open.
    fn current_meeting(&self, st: &State, p: &Plenum, now: DateTime<Utc>) -> Option<String> {
        let ps = st.plenums.get(&p.key)?;
        ps.meetings
            .iter()
            .filter(|(_, m)| m.created && !m.close.done && !m.skipped && !m.cancelled)
            .filter_map(|(id, m)| Some((m.start?, id)))
            .filter(|(start, _)| start.start(self.tz) <= now)
            .max()
            .map(|(_, id)| id.clone())
    }

    /// The next meetings that are not closed yet, from now on (`n` at most): the calendar's,
    /// and open protocols.
    fn upcoming(
        &self,
        st: &mut State,
        p: &Plenum,
        now: DateTime<Utc>,
        n: usize,
    ) -> Vec<(String, MeetingKey)> {
        let ps = st.plenums.entry(p.key.clone()).or_default();
        let mut all: std::collections::BTreeMap<String, Meeting> = ps
            .occurrences
            .iter()
            .map(|o| {
                let m = ps.meetings.get(&o.id).cloned().unwrap_or_default();
                (
                    o.id.clone(),
                    Meeting {
                        start: Some(o.start),
                        end: o.end,
                        ..m
                    },
                )
            })
            .collect();
        for (id, m) in &ps.meetings {
            if m.created {
                all.entry(id.clone()).or_insert_with(|| m.clone());
            }
        }
        let mut list: Vec<(MeetingKey, String)> = all
            .iter()
            .filter(|(_, m)| !m.close.done && !m.skipped && !m.cancelled)
            .filter(|(_, m)| self.end_of(p, m) > now)
            .filter_map(|(id, m)| Some((m.start?, id.clone())))
            .collect();
        list.sort();
        list.truncate(n);
        list.into_iter().map(|(start, id)| (id, start)).collect()
    }

    fn list(
        &self,
        st: &mut State,
        room: &RoomId,
        key: Option<&str>,
        now: DateTime<Utc>,
        scope: Scope,
    ) -> String {
        // A private plenum shows only in its own room (and to admins in private).
        let visible =
            |p: &&Plenum| p.access != Access::Private || p.room == room || scope == Scope::AdminDm;
        let list: Vec<&Plenum> = match key {
            Some(k) => self
                .plenums
                .iter()
                .filter(|p| p.key == k)
                .filter(visible)
                .collect(),
            None => {
                let here = self.plenums_in(room);
                if here.is_empty() {
                    self.plenums.iter().filter(visible).collect()
                } else {
                    here
                }
            }
        };
        if list.is_empty() {
            return format!("No plenum “{}”.", key.unwrap_or(""));
        }
        let mut out = Vec::new();
        for p in list {
            let mut line = format!("📋 **{}** (`{}`)", p.name, p.key);
            match self.next_meeting(st, p, now) {
                Some((id, start)) => {
                    line.push_str(&format!(
                        "\nNext meeting: {}",
                        schedule::describe_meeting(start)
                    ));
                    let m = st.plenums[&p.key].meetings.get(&id);
                    let shared = m.map_or(p.publication, |m| publication(p, m));
                    match m.filter(|m| m.created) {
                        Some(_) if shared == Publication::Confidential => {
                            line.push_str("\nMinutes: confidential, in the wiki")
                        }
                        Some(m) => line.push_str(&format!("\nMinutes: {}", self.link_of(m))),
                        None => {}
                    }
                    line.push_str(&format!(
                        "\nIn the chat: {}",
                        protocol::publication_text(shared)
                    ));
                }
                None => line.push_str("\nNo meeting in the calendar."),
            }
            match &self.calendar_url {
                Some(url) => line.push_str(&format!(
                    "\nMeetings: calendar “{}” in Nextcloud ({url})",
                    p.name
                )),
                None => line.push_str(&format!("\nMeetings: calendar “{}” in Nextcloud", p.name)),
            }
            if let Some(u) = st.plenums[&p.key].urls.get("overview") {
                line.push_str(&format!("\nOverview: {}", self.wiki.link(u)));
            }
            match st.plenums[&p.key].pending_tops.len() {
                0 => {}
                1 => line.push_str("\n1 topic from the chat waits for the next page."),
                n => line.push_str(&format!(
                    "\n{n} topics from the chat wait for the next page."
                )),
            }
            out.push(line);
        }
        out.join("\n\n")
    }

    async fn add_top(
        &self,
        st: &mut State,
        p: &Plenum,
        sender: &Sender,
        text: &str,
        now: DateTime<Utc>,
    ) -> String {
        let top = Top {
            text: text.to_owned(),
            by: sender.name.clone(),
            at: now,
        };
        // The open protocol of the next meeting, if it exists already.
        let target = self.next_meeting(st, p, now).and_then(|(id, _)| {
            st.plenums[&p.key]
                .meetings
                .get(&id)
                .filter(|m| m.created)
                .map(|m| {
                    let link = match publication(p, m) {
                        Publication::Confidential => None,
                        _ => Some(self.link_of(m)),
                    };
                    (id.clone(), m.doc_id.clone(), link)
                })
        });
        let Some((key, doc_id, link)) = target else {
            st.plenums
                .get_mut(&p.key)
                .expect("next_meeting made it")
                .pending_tops
                .push(top);
            return match self.next_meeting(st, p, now) {
                Some((_, start)) => format!(
                    "📝 Noted for {} on {}. The topic goes onto its page as soon as the page is open.",
                    p.name,
                    schedule::describe_meeting(start)
                ),
                None => format!("📝 Noted. {} has no meeting in the calendar yet; the topic goes onto the next page.", p.name),
            };
        };
        match self.add_top_to(&doc_id, &top).await {
            Ok(Some(())) => {
                info!(plenum = %p.key, meeting = %key, "Agenda item added");
                match link {
                    Some(link) => format!("✅ On the page: {link}"),
                    None => "✅ On the page. The meeting is confidential: its page is in the \
                             wiki, not here."
                        .to_owned(),
                }
            }
            Ok(None) => "⚠️ The minutes were deleted. Please ask the admins.".to_owned(),
            Err(e) => {
                warn!(plenum = %p.key, "Agenda item: {e:#}");
                "⚠️ The item could not be added just now. Please write it into the minutes directly, or try again in a moment.".to_owned()
            }
        }
    }

    fn request_close(
        &self,
        st: &mut State,
        p: &Plenum,
        user: &UserId,
        now: DateTime<Utc>,
    ) -> String {
        let Some(key) = self.current_meeting(st, p, now) else {
            return format!(
                "{} has no open minutes of a meeting that has started.",
                p.name
            );
        };
        let end = self.end_of(p, meeting(st, p, &key));
        if now < end && !self.may_close_early(p, user) {
            return format!(
                "⏳ The meeting is on until {}; the minutes close by themselves after it. \
                 Before that only the organizers or the admins close them.",
                end.with_timezone(&self.tz).format("%H:%M")
            );
        }
        let start = meeting(st, p, &key).start;
        meeting(st, p, &key).close.requested = true;
        let shared = publication(p, meeting(st, p, &key));
        let here = match (
            sends(self.effective(st, p).messages, Notice::Summary),
            shared,
        ) {
            (true, Publication::Full) => ", a summary here",
            (true, Publication::Link) => ", the link here",
            _ => "",
        };
        format!(
            "👍 The page of {} is closed in a moment: its result at the top, the decisions into the list, the PDF{here}.",
            start.map(schedule::describe_meeting).unwrap_or_default()
        )
    }

    /// The meetings not closed yet: the open protocols of meetings that began, and the
    /// calendar's dates to come, by their start.
    fn open_meetings(
        &self,
        st: &mut State,
        p: &Plenum,
        now: DateTime<Utc>,
    ) -> Vec<(String, MeetingKey)> {
        let mut list = self.upcoming(st, p, now, usize::MAX);
        for (id, m) in &st.plenums[&p.key].meetings {
            let open = m.created && !m.close.done && !m.skipped && !m.cancelled;
            if let (true, Some(start)) = (open, m.start) {
                if !list.iter().any(|(other, _)| other == id) {
                    list.push((id.clone(), start));
                }
            }
        }
        list.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        list
    }

    /// `!minutes full|link|confidential [day]`: what of a meeting's minutes goes into the room
    /// from now on. Without a day it is the meeting whose minutes are open (it began and is
    /// not closed yet), else the next one. Everyone may share less; sharing more again is for
    /// the organizers, the admins and who set it (a slip of theirs). Saved before the answer:
    /// what the answer says holds after a restart too.
    async fn set_publication(
        &self,
        st: &mut State,
        p: &Plenum,
        user: &UserId,
        mode: Publication,
        when: Option<When>,
        now: DateTime<Utc>,
    ) -> String {
        let open = self.open_meetings(st, p, now);
        let id = match when {
            None => match self.current_meeting(st, p, now) {
                Some(id) => id,
                None => match open.first() {
                    Some((id, _)) => id.clone(),
                    None => return format!("{} has no meeting in the calendar.", p.name),
                },
            },
            Some(when) => {
                let mut on_day: Vec<&(String, MeetingKey)> =
                    open.iter().filter(|(_, s)| when.matches(*s)).collect();
                // a day without its year: the next one (the calendar is read a year ahead)
                if let (None, Some((_, first))) = (when.year, on_day.first()) {
                    let day = first.date();
                    on_day.retain(|(_, s)| s.date() == day);
                }
                match on_day.as_slice() {
                    [(id, _)] => id.clone(),
                    [] => {
                        let closed = st.plenums[&p.key]
                            .meetings
                            .values()
                            .any(|m| m.close.done && m.start.is_some_and(|s| when.matches(s)));
                        return if closed {
                            format!(
                                "The minutes of {} on {} are closed already; the chat got \
                                 what it was set to then.",
                                p.name,
                                when.describe()
                            )
                        } else {
                            format!("{} has no open meeting on {}.", p.name, when.describe())
                        };
                    }
                    several => {
                        let times: Vec<String> = several
                            .iter()
                            .map(|(_, s)| s.0.format("%H:%M").to_string())
                            .collect();
                        return format!(
                            "{} has several meetings on {} ({}): please add the time, e.g. \
                             `!minutes {} {}.{}. {}`.",
                            p.name,
                            when.describe(),
                            times.join(", "),
                            mode.word(),
                            when.day,
                            when.month,
                            times[0]
                        );
                    }
                }
            }
        };
        // A date of the calendar not prepared yet gets its meeting now, to keep the setting.
        let ps = st.plenums.get_mut(&p.key).expect("open_meetings made it");
        if !ps.meetings.contains_key(&id) {
            let Some(occ) = ps.occurrences.iter().find(|o| o.id == id) else {
                return format!("{} has no meeting in the calendar.", p.name);
            };
            let m = Meeting {
                doc_id: uuid::Uuid::new_v4().to_string(),
                start: Some(occ.start),
                end: occ.end,
                ..Default::default()
            };
            ps.meetings.insert(id.clone(), m);
        }
        let m = meeting(st, p, &id);
        let date = m.start.map(schedule::describe_meeting).unwrap_or_default();
        let before = publication(p, m);
        if mode == before {
            return format!(
                "{} on {date}: already so. In the chat: {}.",
                p.name,
                protocol::publication_text(mode)
            );
        }
        let set_it = m.publication.is_some() && m.publication_by.as_deref() == Some(user.as_str());
        if mode < before && !self.may_close_early(p, user) && !set_it {
            return format!(
                "⛔ Only the organizers or the admins share more of {} on {date} again (or who \
                 set it to {}).",
                p.name,
                before.word()
            );
        }
        let (old, old_by) = (m.publication, m.publication_by.clone());
        m.publication = Some(mode);
        m.publication_by = Some(user.to_string());
        let posted = m.announce.done || m.remind.done;
        if let Err(e) = self.save(st).await {
            error!("{e:#}");
            let m = meeting(st, p, &id);
            m.publication = old;
            m.publication_by = old_by;
            return "⚠️ That could not be saved just now; nothing changed. Please try again in a \
                    moment."
                .to_owned();
        }
        info!(plenum = %p.key, meeting = %id, from = before.word(), to = mode.word(), by = %user, "Publication set");
        let icon = match mode {
            Publication::Full => "📋",
            Publication::Link => "🔗",
            Publication::Confidential => "🔒",
        };
        let mut answer = format!(
            "{icon} {} on {date}, from now on in the chat: {}. The minutes are made and closed \
             in the wiki as usual.",
            p.name,
            protocol::publication_text(mode)
        );
        if posted && mode == Publication::Confidential {
            answer.push_str(" The link to them is in the chat already (the announcement).");
        }
        if !sends(self.effective(st, p).messages, Notice::Summary) {
            answer.push_str(
                " (This plenum is quiet: only the link to each new page comes here anyway.)",
            );
        }
        answer
    }
}

/// A name as it is compared: lower case, whitespace collapsed.
fn name_key(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

impl<W: Wiki, C: Chat> Engine<W, C> {
    /// The groups whose people the bot serves ([`config::managed_groups`]): the link codes and
    /// direct chats (main.rs `link_loop`) and the members' read (`members_loop`) use the same.
    pub fn managed_groups(&self) -> BTreeSet<String> {
        config::managed_groups(&self.plenums, &self.subtenant_groups)
    }

    /// Who lives here ([`config::living_groups`]): a stay of someone in none of them is over.
    fn living_groups(&self) -> BTreeSet<String> {
        config::living_groups(&self.plenums, &self.subtenant_groups)
    }

    /// Who the wiki's mentions are: every active person of a fresh read of the directory, by
    /// their shown name and by their login (a mention carries the name the wiki shows, which it
    /// takes from the house login), with their chosen account, else their house account
    /// ([`membership::address`]: a mention is no invitation, so an unchosen house account may
    /// be pinged). A name two people share names nobody.
    pub fn set_people(&self, people: &People) {
        let mut index: HashMap<String, Option<OwnedUserId>> = HashMap::new();
        for person in people.active() {
            let Some(account) = membership::address(people, person) else {
                continue;
            };
            let mut keys = vec![name_key(&person.username)];
            if !person.name.trim().is_empty() {
                keys.push(name_key(&person.name));
            }
            keys.dedup();
            for key in keys {
                index
                    .entry(key)
                    .and_modify(|known| {
                        if known.as_ref() != Some(&account) {
                            *known = None;
                        }
                    })
                    .or_insert_with(|| Some(account.clone()));
            }
        }
        *self.accounts_by_name.lock().unwrap() = index;
    }

    /// The account of the person the wiki shows as `name`, if exactly one.
    fn account_of(&self, name: &str) -> Option<OwnedUserId> {
        self.accounts_by_name
            .lock()
            .unwrap()
            .get(&name_key(name))
            .cloned()
            .flatten()
    }

    /// [`Self::sync_members`] after a read of the directory: when it failed, every room stays
    /// as it is. Err: why nothing changed (the read, or a guard), for the loop's health.
    pub async fn sync_members_after(
        &self,
        read: Result<Snapshot>,
        now: DateTime<Utc>,
    ) -> Result<(), String> {
        match read {
            Ok(snapshot) => {
                let snapshot = Arc::new(snapshot);
                // who the wiki's @ mentions are, for the summaries in the chat
                self.set_people(&snapshot.people);
                *self.snapshot.lock().unwrap() = Some(Arc::clone(&snapshot));
                let synced = self.sync_members(&snapshot, now).await;
                // not when a guard stopped the round: the read is not to be acted on
                if synced.is_ok() && self.me.is_some() {
                    self.remind_stays(&snapshot.people, now).await;
                }
                synced
            }
            Err(e) => {
                warn!("Members: the directory could not be read ({e:#}); nothing changed");
                Err(format!("the directory could not be read: {e:#}"))
            }
        }
    }

    /// The rooms the members' sync manages, each with its plenums: every plenum in the room
    /// has a group (a room with a plenum without one, the house chat, is left alone) and none
    /// says `manage_room = false`.
    fn managed_rooms(&self) -> Vec<(OwnedRoomId, Vec<&Plenum>)> {
        let mut rooms: Vec<OwnedRoomId> = self.plenums.iter().map(|p| p.room.clone()).collect();
        rooms.sort();
        rooms.dedup();
        rooms
            .into_iter()
            .map(|room| {
                let here = self.plenums_in(&room);
                (room, here)
            })
            .filter(|(_, here)| here.iter().all(|p| p.group.is_some() && p.manage_room))
            .collect()
    }

    /// The plenums with a group whose room is not to be managed (`manage_room = false`), by
    /// name: nobody is invited to their rooms or removed from them.
    fn unmanaged_rooms(&self) -> Vec<&str> {
        self.plenums
            .iter()
            .filter(|p| p.group.is_some() && !p.manage_room)
            .map(|p| p.name.as_str())
            .collect()
    }

    /// The rooms of plenums with a group follow it (`crate::membership`): the chosen
    /// account of everyone in a plenum's group (and its `require_group`) is invited once and
    /// is the one that stays; their other accounts stay for the handover (`grace`, and after
    /// it while the chosen one is neither joined nor invited), all of them while they have not
    /// chosen; the accounts of nobody in it are removed, but for the
    /// kept accounts and the room's admins. A room shared by plenums follows all their
    /// groups. Nothing changes while the snapshot is stale or the house's group has nobody
    /// in it (Err: why), a room whose group the directory does not know is left as it is,
    /// and too many removals in one room wait for an admin (`!members confirm`).
    pub async fn sync_members(
        &self,
        snapshot: &Snapshot,
        now: DateTime<Utc>,
    ) -> Result<(), String> {
        let Some(me) = self.me.clone() else {
            return Ok(());
        };
        let _round = self.members_round.lock().await;
        let house = config::house_groups(&self.plenums);
        if let Some(halt) = membership::halt(
            snapshot,
            house.iter().map(String::as_str),
            self.stale_after,
            now.into(),
        ) {
            error!("Members: {halt}; no room is changed");
            return Err(halt.to_string());
        }
        // per person: the plenums they are wanted in without a usable account, and the rooms
        // a deactivated one is removed from
        let mut unreachable: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut deactivated: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        // per person: the handover of their other accounts, over every room it runs in
        let mut handovers: BTreeMap<String, HandoverNews> = BTreeMap::new();
        for (room, here) in self.managed_rooms() {
            let rules: Vec<Rule> = here
                .iter()
                .filter_map(|p| room_rule(p, &house, &self.subtenant_groups))
                .collect();
            match self
                .sync_room(snapshot, &room, &here, &rules, &me, now)
                .await
            {
                Ok(Some(plan)) => {
                    let label = room_label(&here);
                    for (id, h) in &plan.handover {
                        let Ok(chosen) = OwnedUserId::try_from(h.chosen.as_str()) else {
                            continue;
                        };
                        if h.outgoing.is_empty() {
                            continue;
                        }
                        let until = h.until(&self.grace);
                        let news = handovers.entry(id.clone()).or_insert_with(|| HandoverNews {
                            chosen,
                            accounts: BTreeSet::new(),
                            rooms: BTreeSet::new(),
                            since: h.since,
                            until,
                            pending: false,
                            waiting: false,
                            absent: BTreeSet::new(),
                        });
                        match h.presence {
                            Presence::Joined => {}
                            Presence::Invited => {
                                news.pending = true;
                                news.waiting |= h.joined.is_none();
                            }
                            Presence::Absent => {
                                news.absent.insert(label.clone());
                            }
                        }
                        news.accounts.extend(h.outgoing.iter().cloned());
                        news.rooms.insert(label.clone());
                        news.since = news.since.min(h.since);
                        news.until = news.until.max(until);
                    }
                    for id in plan.unreachable {
                        unreachable.entry(id).or_default().insert(label.clone());
                    }
                    for person in plan.remove.into_iter().filter_map(|r| r.deactivated) {
                        deactivated.entry(person).or_default().insert(label.clone());
                    }
                }
                Ok(None) => {}
                Err(e) => warn!(%room, "Members: {e:#}"),
            }
        }
        self.tell_about_people(snapshot, &unreachable, &deactivated, &handovers, now)
            .await;
        Ok(())
    }

    /// One room's round; None when it is left alone (an unknown group).
    async fn sync_room(
        &self,
        snapshot: &Snapshot,
        room: &RoomId,
        here: &[&Plenum],
        rules: &[Rule],
        me: &UserId,
        now: DateTime<Utc>,
    ) -> Result<Option<membership::Plan>> {
        let current = self.chat.members(room).await?;
        let mut st = self.state.lock().await;
        let remembered = st.rooms.entry(room.to_string()).or_default();
        let plan = match membership::plan(
            snapshot,
            rules,
            &current,
            &self.keep,
            me,
            remembered,
            &self.grace,
            now,
        ) {
            Ok(plan) => plan,
            Err(skip) => {
                warn!(%room, "Members: {skip}; the room is left as it is");
                return Ok(None);
            }
        };
        remembered.forget_others(&plan.tolerated);
        remembered.handover = plan.handover.clone();
        for account in &plan.frozen {
            warn!(%room, %account, "Members: two people claim the account; neither invited nor removed");
        }
        let gate = membership::gate(remembered, &plan.remove, plan.humans, now);
        let groups: Vec<&str> = rules.iter().map(|r| r.group.as_str()).collect();
        let required: BTreeSet<&str> = rules
            .iter()
            .flat_map(|r| r.require.iter().map(String::as_str))
            .collect();
        let reason = if required.is_empty() {
            format!("not in the group {}", groups.join(", "))
        } else {
            format!(
                "not in the group {} or in none of {}",
                groups.join(", "),
                required.into_iter().collect::<Vec<_>>().join(", ")
            )
        };
        match gate {
            Gate::Go => {
                for r in &plan.remove {
                    let user = &r.account;
                    // what the person sees: an account they gave up gets its successor named
                    let (reason, why) = match &r.replaced_by {
                        Some(chosen) => (replaced_reason(chosen), "the handover is over"),
                        None => (reason.clone(), "not in the group"),
                    };
                    match self.chat.remove(room, user, &reason).await {
                        Ok(()) => info!(%room, %user, "Members: removed ({why})"),
                        Err(e) => warn!(%room, %user, "Members: removing failed: {e:#}"),
                    }
                }
            }
            Gate::Held { limit, tell } => {
                warn!(%room, removals = plan.remove.len(), limit, "Members: too many removals at once; held until an admin confirms");
                if tell {
                    // the hold's episode (digest, since when): the same plan held again later
                    // is a new message, not a resend the homeserver drops
                    let episode = remembered
                        .hold
                        .as_ref()
                        .map(membership::Hold::episode)
                        .unwrap_or_default();
                    let digest = remembered
                        .hold
                        .as_ref()
                        .map(membership::Hold::digest)
                        .unwrap_or_default();
                    let text = hold_notice(room, here, &plan, limit, &digest);
                    let key = format!("members-hold:{room}:{episode}");
                    match self.chat.tell_admins(&text, &key).await {
                        Ok(()) => {
                            if let Some(hold) = st
                                .rooms
                                .get_mut(room.as_str())
                                .and_then(|r| r.hold.as_mut())
                            {
                                hold.told = true;
                            }
                        }
                        Err(e) => warn!(%room, "Members: telling the admins failed: {e:#}"),
                    }
                }
            }
        }
        for user in &plan.invite {
            let remembered = st.rooms.entry(room.to_string()).or_default();
            match self.chat.invite(room, user).await {
                Ok(()) => {
                    info!(%room, %user, "Members: invited (in the group)");
                    remembered.record_invited(user);
                }
                Err(e) => {
                    // an account that does not exist (yet): tried again a day later
                    info!(%room, %user, "Members: invitation failed, again in a day: {e:#}");
                    remembered.record_failed(user, now);
                }
            }
        }
        let remembered = st.rooms.entry(room.to_string()).or_default();
        remembered.record_present(&current, &plan.tolerated);
        // the handovers as the invitations left them (an account invited now is invited)
        let mut plan = plan;
        plan.handover = remembered.handover.clone();
        self.save(&st).await?;
        Ok(Some(plan))
    }

    /// After the rooms: ask who has no usable account to choose one (`ask_to_choose`), tell
    /// who chose an account until when their other accounts stay (once per handover, at the
    /// chosen account), and tell the admins once about a choice that cannot be used, an
    /// account two people claim, who cannot be invited (the list, again when someone is added
    /// to it) and deactivated people still in a room. Every notice's key names its episode
    /// (the day it was found, what it is about, when a handover began), since the homeserver
    /// drops a key it has seen before.
    async fn tell_about_people(
        &self,
        snapshot: &Snapshot,
        unreachable: &BTreeMap<String, BTreeSet<String>>,
        deactivated: &BTreeMap<String, BTreeSet<String>>,
        handovers: &BTreeMap<String, HandoverNews>,
        now: DateTime<Utc>,
    ) {
        let people = &snapshot.people;
        let day = now.date_naive();
        let mut st = self.state.lock().await;
        st.people.tidy(people);
        for (account, names) in st.people.untold_conflicts(people) {
            warn!(%account, claimants = %names.join(", "), "Members: two people claim the account");
            let key = format!(
                "members-conflict:{account}:{}:{day}",
                membership::digest(&names)
            );
            match self
                .chat
                .tell_admins(&conflict_notice(&account, &names), &key)
                .await
            {
                Ok(()) => st.people.record_conflict(&account, &names),
                Err(e) => warn!(%account, "Members: telling the admins failed: {e:#}"),
            }
        }
        let lines: BTreeSet<String> = unreachable
            .iter()
            .filter_map(|(id, rooms)| {
                let person = people.by_id(id)?;
                Some(unreachable_line(person, people.contact(person), rooms))
            })
            .collect();
        if st.people.unreachable_is_news(&lines) {
            let text = unreachable_notice(&lines, self.ask_to_choose && self.choose_url.is_some());
            let key = format!("members-unreachable:{}:{day}", membership::digest(&lines));
            match self.chat.tell_admins(&text, &key).await {
                Ok(()) => st.people.record_unreachable(lines),
                Err(e) => warn!("Members: telling the admins failed: {e:#}"),
            }
        } else {
            // shrunk or the same: remembered, so who comes back is news again
            st.people.record_unreachable(lines);
        }
        for (id, rooms) in unreachable {
            let Some(person) = people.by_id(id) else {
                continue;
            };
            if let Contact::Invalid(why) = people.contact(person) {
                if !st.people.invalid.contains(id) {
                    let text = invalid_notice(person, why, self.choose_url.as_deref());
                    let chosen = match &person.choice {
                        Choice::Account(a) => a.to_string(),
                        _ => "malformed".to_owned(),
                    };
                    match self
                        .chat
                        .tell_admins(&text, &format!("members-invalid:{id}:{chosen}:{day}"))
                        .await
                    {
                        Ok(()) => {
                            st.people.invalid.insert(id.clone());
                        }
                        Err(e) => {
                            warn!(person = %person.username, "Members: telling the admins failed: {e:#}")
                        }
                    }
                }
            }
            let Some(url) = self.choose_url.as_deref().filter(|_| self.ask_to_choose) else {
                continue;
            };
            if !st.people.may_ask(id, now) {
                continue;
            }
            // every account of theirs (house account and links): where they read
            let to: Vec<&UserId> = people.accounts(person).collect();
            let times = st.people.asked.get(id).map_or(0, |a| a.times);
            let text = choose_message(person, rooms, url, self.me.as_deref());
            let mut later = false;
            for account in &to {
                let key = format!("members-ask:{id}:{times}:{day}:{account}");
                match self.chat.message_person(account, &text, &key).await {
                    Ok(()) => {
                        info!(person = %person.username, %account, "Members: asked to choose an account")
                    }
                    Err(e) if e.is::<AskAgain>() => {
                        info!(person = %person.username, %account, "Members: asking to choose waits for the next round: {e:#}");
                        later = true;
                    }
                    Err(e) => {
                        info!(person = %person.username, %account, "Members: asking to choose failed: {e:#}")
                    }
                }
            }
            // counted when tried: an account that does not exist yet is not asked every round;
            // one the server could not judge is asked again next round (the others drop the
            // same key again)
            if !later {
                st.people.record_asked(id, now);
            }
        }
        for (id, news) in handovers {
            if !st.people.handover_is_news(id, &news.chosen) {
                continue;
            }
            let Some(person) = people.by_id(id) else {
                continue;
            };
            let text = handover_message(
                person,
                news,
                self.grace.after_join,
                self.choose_url.as_deref(),
                self.tz,
            );
            let key = format!(
                "members-handover:{id}:{}:{}",
                news.chosen,
                news.since.to_rfc3339()
            );
            let to = &news.chosen;
            match self.chat.message_person(to, &text, &key).await {
                Ok(()) => {
                    info!(person = %person.username, account = %to, "Members: told about the handover")
                }
                Err(e) if e.is::<AskAgain>() => {
                    info!(person = %person.username, account = %to, "Members: telling about the handover waits for the next round: {e:#}");
                    continue;
                }
                Err(e) => {
                    // the admins see it in `!members`; the kick names the chosen account too
                    info!(person = %person.username, account = %to, "Members: telling about the handover failed: {e:#}")
                }
            }
            // told when tried, like asking: an account that cannot be written to is not tried
            // every round
            st.people.record_handover(id, &news.chosen);
        }
        for (id, rooms) in deactivated {
            if st.people.deactivated.contains(id) {
                continue;
            }
            let Some(person) = people.by_id(id) else {
                continue;
            };
            let text = deactivated_notice(person, rooms);
            let key = format!(
                "members-deactivated:{id}:{}:{day}",
                membership::digest(rooms)
            );
            match self.chat.tell_admins(&text, &key).await {
                Ok(()) => {
                    st.people.deactivated.insert(id.clone());
                }
                Err(e) => {
                    warn!(person = %person.username, "Members: telling the admins failed: {e:#}")
                }
            }
        }
        self.save_or_log(&st).await;
    }

    /// The admins hear of the end of a person's stay ([`crate::stay`]): before it, on the day,
    /// and when it is overdue, each once per person and date, in their direct chats with the bot
    /// (a notice that cannot be sent is tried again at the next read).
    async fn remind_stays(&self, people: &People, now: DateTime<Utc>) {
        let today = self.today(now);
        let mut st = self.state.lock().await;
        stay::tidy(&mut st.stays, people);
        let due = stay::due(
            people,
            &self.living_groups(),
            &st.stays,
            today,
            self.stay_reminder_days,
        );
        for reminder in &due {
            let text = stay::notice(reminder, today);
            match self.chat.tell_admins(&text, &reminder.key(today)).await {
                Ok(()) => {
                    info!(person = %reminder.person.username, until = %reminder.until, stage = reminder.stage.word(), "Members: told the admins about the end of a stay");
                    stay::record(&mut st.stays, reminder);
                }
                Err(e) => {
                    warn!(person = %reminder.person.username, "Members: telling the admins failed: {e:#}")
                }
            }
        }
        self.save_or_log(&st).await;
    }

    /// The managed room an admin means: a plenum key, a room ID or an alias.
    async fn managed_room(&self, target: &str) -> Option<OwnedRoomId> {
        let managed = self.managed_rooms();
        let room = if let Some(p) = self.plenums.iter().find(|p| p.key == target) {
            p.room.clone()
        } else if target.starts_with('#') {
            match self.chat.resolve_alias(target).await {
                Ok(room) => room,
                Err(e) => {
                    warn!(alias = %target, "Members: the alias could not be resolved: {e:#}");
                    return None;
                }
            }
        } else {
            OwnedRoomId::try_from(target).ok()?
        };
        managed
            .into_iter()
            .find(|(r, _)| *r == room)
            .map(|(r, _)| r)
    }

    /// `!members`: the held removals and the running handovers.
    async fn members_overview(&self, now: DateTime<Utc>) -> String {
        let st = self.state.lock().await;
        let mut lines = Vec::new();
        let mut handovers = Vec::new();
        for (room, here) in self.managed_rooms() {
            let remembered = st.rooms.get(room.as_str());
            for h in remembered
                .into_iter()
                .flat_map(|r| r.handover.values())
                .filter(|h| !h.outgoing.is_empty())
            {
                let until = h.until(&self.grace).with_timezone(&self.tz);
                let failed = remembered.is_some_and(|r| r.failed.contains_key(&h.chosen));
                let state = match h.presence {
                    Presence::Joined => String::new(),
                    Presence::Invited if h.joined.is_none() => " (invited, not joined yet)".into(),
                    Presence::Invited => " (invited again, not joined)".into(),
                    Presence::Absent => format!(
                        " ({}{}: the old {} until it is)",
                        if failed {
                            "its invitation failed"
                        } else if h.invited {
                            "declined or left after the handover's invitation"
                        } else {
                            "not in the room"
                        },
                        if h.overdue(&self.grace, now) {
                            ", past the end"
                        } else {
                            ""
                        },
                        if h.outgoing.len() == 1 {
                            "account stays"
                        } else {
                            "accounts stay"
                        },
                    ),
                };
                handovers.push(format!(
                    "- {}: {} → {}, until {}{state}",
                    room_label(&here),
                    h.outgoing.iter().cloned().collect::<Vec<_>>().join(", "),
                    h.chosen,
                    until.format("%-d %b %Y %H:%M"),
                ));
            }
            let Some(hold) = st.rooms.get(room.as_str()).and_then(|r| r.hold.as_ref()) else {
                continue;
            };
            let accounts: Vec<&str> = hold.accounts.iter().map(String::as_str).collect();
            lines.push(format!(
                "- {} (`{}`): {} removals held as `{}`{}: {}",
                room_label(&here),
                here[0].key,
                accounts.len(),
                hold.digest(),
                if hold.confirmed { ", confirmed" } else { "" },
                accounts.join(", ")
            ));
        }
        let (read, stays) = match &*self.snapshot.lock().unwrap() {
            Some(s) => (
                format!(
                    "The directory was last read {} min ago.",
                    s.age(now.into()).as_secs() / 60
                ),
                stay::overview(
                    &s.people,
                    &self.living_groups(),
                    self.today(now),
                    self.stay_reminder_days,
                ),
            ),
            None => (
                "The directory has not been read since the start.".to_owned(),
                Vec::new(),
            ),
        };
        let held = if lines.is_empty() {
            "No removals are held.".to_owned()
        } else {
            format!(
                "Held removals (`!members confirm <key> <digest>` carries out that plan once):\n{}",
                lines.join("\n")
            )
        };
        let handed = if handovers.is_empty() {
            String::new()
        } else {
            format!(
                "\n\nHandovers (other accounts of people who chose one: kept until {} days \
                 after the chosen account joined, {} days at most, and never while the chosen \
                 account is neither joined nor invited):\n{}",
                self.grace.after_join.num_days(),
                self.grace.max.num_days(),
                handovers.join("\n")
            )
        };
        let stays = if stays.is_empty() {
            String::new()
        } else {
            format!(
                "\n\nStays ending within {} days or ended (the directory's `stay_until`; \
                 nothing happens by itself):\n{}",
                self.stay_reminder_days,
                stays.join("\n")
            )
        };
        let unmanaged = self.unmanaged_rooms();
        let unmanaged = if unmanaged.is_empty() {
            String::new()
        } else {
            format!(
                "\n\nNot managed (`manage_room = false`): {}. Nobody is invited to these rooms \
                 or removed from them.",
                unmanaged.join(", ")
            )
        };
        format!("{held}{handed}{stays}{unmanaged}\n\n{read}")
    }

    /// `!members confirm <room> <digest>`: the room's held removals go once, at once if the
    /// directory's last read is fresh, and only if the plan held is the one whose digest the
    /// admin names (from the notice or `!members`) and is still the same then. Another digest:
    /// nothing is confirmed, the answer shows the plan held.
    async fn confirm_removals(&self, target: &str, digest: &str, now: DateTime<Utc>) -> String {
        let Some(room) = self.managed_room(target).await else {
            return format!(
                "⛔ No room whose members I keep matches “{target}” (a plenum key, room ID or alias)."
            );
        };
        let key = self
            .plenums_in(&room)
            .first()
            .map_or_else(|| room.to_string(), |p| p.key.clone());
        let held: BTreeSet<String> = {
            let mut st = self.state.lock().await;
            let Some(remembered) = st.rooms.get_mut(room.as_str()) else {
                return format!("Nothing is held in {room}.");
            };
            match remembered.confirm(digest) {
                Confirm::Nothing => return format!("Nothing is held in {room}."),
                Confirm::Other {
                    digest: held,
                    accounts,
                } => {
                    let named = if digest.is_empty() {
                        "no digest was given".to_owned()
                    } else {
                        format!("not “{digest}”")
                    };
                    return format!(
                        "⛔ The plan held in {room} is `{held}` ({named}): nothing was confirmed. \
                         It removes {n}: {list}.\n\nIf that is right: `!members confirm {key} {held}`.",
                        n = accounts.len(),
                        list = accounts.join(", "),
                    );
                }
                Confirm::Confirmed => remembered
                    .hold
                    .as_ref()
                    .map(|h| h.accounts.clone())
                    .unwrap_or_default(),
            }
        };
        {
            let st = self.state.lock().await;
            if let Err(e) = self.save(&st).await {
                error!("{e:#}");
                return "⚠️ The confirmation could not be saved; nothing changed.".to_owned();
            }
        }
        let snapshot = self.snapshot.lock().unwrap().clone();
        if let Some(snapshot) = snapshot {
            if let Err(why) = self.sync_members(&snapshot, now).await {
                return format!(
                    "Confirmed, but nothing changes now ({why}): the removals go at the next \
                     good read of the directory if the plan is still the same."
                );
            }
        }
        let hold = self
            .state
            .lock()
            .await
            .rooms
            .get(room.as_str())
            .and_then(|r| r.hold.clone());
        match hold {
            None => {
                // who of the plan is gone now (a kick that failed is in the log)
                let here: BTreeSet<String> = match self.chat.members(&room).await {
                    Ok(current) => current.iter().map(|m| m.id.to_string()).collect(),
                    Err(e) => {
                        warn!(%room, "Members: reading the room after the removals: {e:#}");
                        BTreeSet::new()
                    }
                };
                let (still, gone): (Vec<&String>, Vec<&String>) =
                    held.iter().partition(|a| here.contains(*a));
                let list =
                    |v: &[&String]| v.iter().map(|a| a.as_str()).collect::<Vec<_>>().join(", ");
                let mut answer = format!(
                    "✅ The held removals in {room} were carried out: removed {}.",
                    if gone.is_empty() {
                        "nobody".to_owned()
                    } else {
                        list(&gone)
                    }
                );
                if !still.is_empty() {
                    answer.push_str(&format!(
                        " Still there (removing failed, see the log): {}.",
                        list(&still)
                    ));
                }
                answer
            }
            Some(hold) if hold.confirmed => format!(
                "Confirmed: the removals in {room} go at the next good read of the directory, \
                 if the plan is still the same."
            ),
            Some(_) => format!(
                "The plan for {room} changed since it was held: nothing was removed. The admins \
                 hear of the new one."
            ),
        }
    }
}

/// The rule of a plenum's room (`crate::membership::Rule`): its group, and who of it
/// counts: its `require_group`. A kitchen (access `members`) that requires the house's group
/// (`house`, the default) takes the members who live here, so `subtenant_groups` count too;
/// the house plenum's room (its own group, no requirement) and a private plenum's (finance)
/// never take them. None without a group.
pub(crate) fn room_rule(
    p: &Plenum,
    house: &BTreeSet<String>,
    subtenant_groups: &[String],
) -> Option<Rule> {
    let group = p.group.clone()?;
    let mut require: Vec<String> = p.require_group.iter().cloned().collect();
    let lives_here =
        p.access == Access::Members && p.require_group.as_ref().is_some_and(|r| house.contains(r));
    if lives_here {
        require.extend(subtenant_groups.iter().cloned());
    }
    require.sort();
    require.dedup();
    Some(Rule { group, require })
}

/// A room by its plenums' names.
fn room_label(here: &[&Plenum]) -> String {
    here.iter()
        .map(|p| p.name.as_str())
        .collect::<Vec<_>>()
        .join(" / ")
}

/// The reason a removed outgoing account sees (German: what the house speaks).
fn replaced_reason(chosen: &UserId) -> String {
    format!("Ersetzt durch dein gewähltes Konto {chosen} (Einstellungen → Matrix-Konten)")
}

/// A person's handover over every room it runs in, for their notice.
struct HandoverNews {
    /// The account they chose: the one written to.
    chosen: OwnedUserId,
    /// Their other accounts kept for now.
    accounts: BTreeSet<String>,
    /// The rooms (by their plenums' names) these are in.
    rooms: BTreeSet<String>,
    /// When the earliest of the rooms' handovers began: the notice's episode.
    since: DateTime<Utc>,
    /// When the last of them ends at the latest.
    until: DateTime<Utc>,
    /// The chosen account has an invitation it has not accepted in one of the rooms.
    pending: bool,
    /// …and it never joined there: the handover ends a while after it does.
    waiting: bool,
    /// The rooms the chosen account is neither joined nor invited to (its invitation failed,
    /// or it declined or left): the old accounts stay there until it is.
    absent: BTreeSet<String>,
}

fn hold_notice(
    room: &RoomId,
    here: &[&Plenum],
    plan: &membership::Plan,
    limit: usize,
    digest: &str,
) -> String {
    let accounts: Vec<String> = plan
        .remove
        .iter()
        .map(|r| match &r.replaced_by {
            Some(chosen) => format!("{} (handed over to {chosen})", r.account),
            None => r.account.to_string(),
        })
        .collect();
    format!(
        "⏸️ **Members: {n} removals held** in {label} ({room}): more than {limit} at once \
         ({humans} people in the room), so nobody is removed there until an admin confirms. \
         They would be: {list}.\n\n\
         Invitations still go out. If this is right: `!members confirm {key} {digest}` here \
         (this plan only: a changed one is held anew). If the directory is wrong, fix it \
         there: the hold ends by itself when the plan shrinks.",
        n = accounts.len(),
        label = room_label(here),
        humans = plan.humans,
        list = accounts.join(", "),
        key = here[0].key,
    )
}

/// An account two or more active people claim: it counts for nobody.
fn conflict_notice(account: &UserId, names: &[&str]) -> String {
    format!(
        "⚠️ **Members:** {account} is a Matrix account of {names} in the directory. It counts \
         for none of them: it is not invited, and stays only in rooms one of them belongs in. \
         Take it off the person whose account it is not (the link, or their chosen account).",
        names = names
            .iter()
            .map(|name| crate::minutes::literal(name))
            .collect::<Vec<_>>()
            .join(" and "),
    )
}

/// One person who cannot be invited, as the admins' list shows them.
fn unreachable_line(
    person: &mxbot_common::directory::Person,
    contact: Contact,
    rooms: &BTreeSet<String>,
) -> String {
    let why = match contact {
        Contact::Invalid(_) => "their choice cannot be used",
        _ => "has not chosen",
    };
    format!(
        "{} ({why}): {}",
        crate::minutes::literal(&person.username),
        rooms.iter().cloned().collect::<Vec<_>>().join(", ")
    )
}

/// Who is wanted in a room but cannot be invited, for the admins.
fn unreachable_notice(lines: &BTreeSet<String>, asking: bool) -> String {
    let asked = if asking {
        "I ask each of them to choose (`ask_to_choose`)."
    } else {
        "Nobody asks them: `[members] ask_to_choose` is off (house-infra matrix.yml, plenum-bot's \
         `members`), so tell them, or switch it on."
    };
    format!(
        "📭 **Members: {n} {people} cannot be invited** to the rooms they belong in until \
         they choose their Matrix account (where they are already, they stay). {asked}\n{list}",
        n = lines.len(),
        people = if lines.len() == 1 { "person" } else { "people" },
        list = lines
            .iter()
            .map(|l| format!("- {l}"))
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

fn invalid_notice(
    person: &mxbot_common::directory::Person,
    why: Invalid,
    url: Option<&str>,
) -> String {
    let chosen = match &person.choice {
        Choice::Account(id) => id.to_string(),
        _ => "something that is no Matrix ID".to_owned(),
    };
    let why = match why {
        Invalid::Malformed => "it is no Matrix ID",
        Invalid::NotTheirs => "it is neither their house account nor one of their links",
        Invalid::Conflict => "another active person claims it too",
    };
    let fix = url.map_or(String::new(), |u| format!(" ({u})"));
    format!(
        "⚠️ **Members:** {user} chose {chosen} as their Matrix account, which cannot be used: \
         {why}. Nobody new is invited for them until they choose again{fix}.",
        user = crate::minutes::literal(&person.username),
    )
}

fn deactivated_notice(
    person: &mxbot_common::directory::Person,
    rooms: &BTreeSet<String>,
) -> String {
    let accounts: Vec<&str> = person.accounts.iter().map(|a| a.as_str()).collect();
    format!(
        "🚪 **Members:** {user} is deactivated in the directory and goes out of {rooms} (held \
         removals once confirmed). Their Matrix account ({accounts}) is still active: logging \
         it out or suspending it is a human step (house-infra docs/OPERATIONS.md, offboarding).",
        user = crate::minutes::literal(&person.username),
        rooms = rooms.iter().cloned().collect::<Vec<_>>().join(", "),
        accounts = accounts.join(", "),
    )
}

/// "a", "a und b", "a, b und c".
fn german_list(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} und {last}", rest.join(", ")),
    }
}

/// What a person who chose an account hears once per handover, at that account (German).
fn handover_message(
    person: &mxbot_common::directory::Person,
    news: &HandoverNews,
    after_join: Duration,
    url: Option<&str>,
    tz: Tz,
) -> String {
    let name = if person.name.trim().is_empty() {
        person.username.as_str()
    } else {
        person.name.trim()
    };
    let accounts: Vec<&str> = news.accounts.iter().map(String::as_str).collect();
    let rooms: Vec<&str> = news.rooms.iter().map(String::as_str).collect();
    let days = match after_join.num_days() {
        1 => "einen Tag".to_owned(),
        n => format!("{n} Tage"),
    };
    let fix = url.map_or(String::new(), |u| format!(" ({u})"));
    let join = match (news.pending, news.waiting) {
        (true, true) => format!(
            " Nimm die Einladung an {chosen} an: {days} danach ist der Wechsel dort fertig \
             (früher als dieses Datum).",
            chosen = news.chosen,
        ),
        (true, false) => format!(" Nimm die Einladung an {chosen} an.", chosen = news.chosen),
        _ => String::new(),
    };
    let absent: Vec<&str> = news.absent.iter().map(String::as_str).collect();
    let missing = if absent.is_empty() {
        String::new()
    } else {
        format!(
            " In {rooms} ist {chosen} gerade weder drin noch eingeladen (die Einladung ging \
             nicht durch oder wurde abgelehnt): dort {stay} {old}, bis {chosen} im Raum ist.",
            rooms = german_list(&absent),
            chosen = news.chosen,
            stay = if accounts.len() == 1 {
                "bleibt"
            } else {
                "bleiben"
            },
            old = german_list(&accounts),
        )
    };
    format!(
        "🔁 Hallo {name}! Dein Konto für die Hausräume ist jetzt {chosen}. {old} {stays} noch \
         bis spätestens {until} in {rooms}, danach nur noch {chosen}.{join}{missing}\n\n\
         Willst du ein anderes Konto nutzen, ändere es in den Einstellungen unter \
         „Matrix-Konten“{fix}.",
        chosen = news.chosen,
        old = german_list(&accounts),
        stays = if accounts.len() == 1 {
            "bleibt"
        } else {
            "bleiben"
        },
        until = news
            .until
            .with_timezone(&tz)
            .format("%-d.%-m.%Y, %H:%M Uhr"),
        rooms = german_list(&rooms),
    )
}

/// The request to choose an account (German: what the house speaks).
fn choose_message(
    person: &mxbot_common::directory::Person,
    rooms: &BTreeSet<String>,
    url: &str,
    me: Option<&UserId>,
) -> String {
    let name = if person.name.trim().is_empty() {
        person.username.as_str()
    } else {
        person.name.trim()
    };
    let house = person
        .house
        .as_ref()
        .map_or(String::new(), |h| format!(" ({h})"));
    let bot = me.map_or("mich".to_owned(), |m| format!("mich ({m})"));
    format!(
        "👋 Hallo {name}! Damit dich die Bots des Hauses in deine Räume einladen können \
         ({rooms}), wähle bitte einmal dein Matrix-Konto fürs Haus:\n\n{url}\n\n\
         Dort nimmst du dein Hauskonto{house} oder ein anderes Konto, das du vorher verknüpfst: \
         schreib dazu von diesem anderen Konto aus `!link {username}` an {bot} und gib den Code \
         dort ein.\n\n\
         Bis du gewählt hast, lade ich dich in keinen Raum neu ein; wo du schon bist, bleibst du.",
        rooms = rooms.iter().cloned().collect::<Vec<_>>().join(", "),
        username = person.username,
    )
}

pub fn help() -> String {
    "📋 **Plenum bot**\n\n\
     Each meeting has a page in the wiki: its topics, prepared there, and its minutes. Add a \
     topic as a heading under \"Topics\"; at the plenum its result goes after \"Result:\", \
     a decision as a line starting with \"Decision:\". A topic whose result stays empty \
     comes onto the next page.\n\n\
     `!plenum`: the next plenum and its page\n\
     `!top <topic>`: a topic onto the next page (the next lines: what it is about); or reply \
     to a message with `!top`\n\
     `!plenum settings`: what the bot posts here and when (`!plenum set <name> <value>`, \
     `!plenum reset <name>`)\n\
     `!minutes done`: close the page now (result, decisions, PDF)\n\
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
        .to_owned()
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
