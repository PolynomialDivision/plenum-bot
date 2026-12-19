//! What the bot remembers between restarts (`store/state.json`).
//!
//! Every step of a meeting is recorded as soon as it is done, and a message's transaction
//! ID before it is sent: a restart in the middle repeats nothing that already happened
//! (the homeserver drops a resend with the same transaction ID) and skips nothing.

use std::{collections::BTreeMap, path::Path};

use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    calendar::Occurrence,
    config::Publication,
    membership::{Notices, Remembered},
    schedule::MeetingKey,
};

/// Meetings kept per plenum; older ones are dropped (their protocols stay in Outline).
const KEEP_MEETINGS: usize = 60;

/// Decisions the overview shows (the full list is the decision document).
pub const KEEP_DECISIONS: usize = 10;

/// Withheld tasks kept per plenum (the newest): far more than ever stay open at once.
const KEEP_WITHHELD: usize = 200;

#[derive(Serialize, Deserialize, Default, Debug)]
pub struct State {
    #[serde(default)]
    pub plenums: BTreeMap<String, PlenumState>,
    /// Per room ID: whom the bot invited there, failed invitations, removals held and the
    /// running handovers (a member's other accounts kept for a while after their choice;
    /// rooms of plenums with a group).
    #[serde(default)]
    pub rooms: BTreeMap<String, Remembered>,
    /// Per person (their username): what the admins and they were told about their accounts.
    #[serde(default)]
    pub people: Notices,
    /// Per person (their username): what the admins were told about the end of their stay
    /// (`stay_until`; [`crate::stay`]). Left out when empty, so an older image reads the file.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub stays: crate::stay::Memory,
    /// The rooms' own settings (`store/settings.json` beside the state, a file of its own so
    /// an older image after a rollback neither drops nor overwrites them).
    #[serde(skip)]
    pub settings: crate::plenum_settings::Store,
    /// What the bot keeps of minutes posted in the chat (`store/minutes.json`, a file of its
    /// own for the same reason).
    #[serde(skip)]
    pub minutes: MinutesStore,
}

/// Filings kept per plenum (the oldest go; their copies stay in the wiki).
const KEEP_FILINGS: usize = 60;

/// Tasks closed from the chat kept per plenum (the newest).
const KEEP_DONE: usize = 200;

/// `store/minutes.json`: minutes taken from the chat (docs/CHAT-MINUTES.md).
#[derive(Serialize, Deserialize, Default, Debug)]
pub struct MinutesStore {
    /// By plenum key.
    #[serde(default)]
    pub plenums: BTreeMap<String, PlenumMinutes>,
}

#[derive(Serialize, Deserialize, Default, Debug, Clone)]
pub struct PlenumMinutes {
    /// By what they are filed under: a meeting's occurrence ID, or "day:2026-11-15".
    #[serde(default)]
    pub filings: BTreeMap<String, Filing>,
    /// The minutes message the bot pinned in the room.
    #[serde(default)]
    pub pinned: Option<String>,
    /// The pin the room did not let the bot make (logged once; tried again for another).
    #[serde(default)]
    pub pin_refused: Option<String>,
    /// The latest minutes the bot posted from the wiki (`publication: full`): pinned like
    /// chat minutes, whichever meeting is later.
    #[serde(default)]
    pub wiki_message: Option<WikiMessage>,
    /// When messages were taken, for the limit per day.
    #[serde(default)]
    pub taken: Vec<DateTime<Utc>>,
}

/// A minutes message the bot posted.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct WikiMessage {
    pub day: chrono::NaiveDate,
    pub event: String,
}

/// A meeting's (or a day's) chat minutes and their section on the meeting's page
/// (docs/CHAT-MINUTES.md §2).
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Filing {
    pub day: chrono::NaiveDate,
    /// The ID of the page the bot makes for the day when there is no meeting's page: chosen and
    /// saved before the page is made. (In a filing from before the one-page minutes: its
    /// copy, a document of its own.)
    pub doc_id: String,
    /// The section is on the page. In a filing from before, with no `page`: its copy was made
    /// (left as it is until `!minutes migrate`).
    #[serde(default)]
    pub created: bool,
    /// The page the minutes are a section of: the meeting's page, or the page made for their
    /// day (`doc_id`). Set and saved before the first write.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// The bot made the page (`doc_id`) for the minutes' day.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub day_page: bool,
    /// Each line of the messages as last carried into the section, with the section's line
    /// that holds it (`merge`): what the next edit of a message is applied against.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pairs: Vec<crate::merge::Pair>,
    /// The write under way, saved before it: a section that reads like it is the bot's own
    /// write whose answer was lost, not a change by people.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writing: Option<Writing>,
    /// The section's notice as the bot last wrote it (when the messages were posted and
    /// edited): written again only when it says something else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
    /// The section has lines the messages have not (people changed it in the wiki, or a
    /// change of a message could not be applied): the page is ahead, and what is read for the
    /// plenum's lists is read from the section.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ahead: bool,
    /// The changes of the messages a write could not apply (the wiki had changed those
    /// lines), until the admins have heard of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<String>,
    /// A change of the messages is not on the page: Outline did not take the write. Tried
    /// again at every check of the section; `!minutes` on the message says so meanwhile.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unwritten: bool,
    /// The messages were withdrawn and the section stayed on the page as its own text, since
    /// people had changed it there (`!minutes` on the message says so).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub left: bool,
    /// The withdrawn messages (their events) of which lines stayed on the page while other
    /// messages keep the section: the lines people had changed or added in their part, moved
    /// under the withdrawn notice (`!minutes` on such a message says so).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_of: Vec<String>,
    /// A block for the decision list that is being appended (its heading and decisions):
    /// saved before the append, so a block that landed before a failure is found again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listing: Option<(String, Vec<String>)>,
    /// The page is archived or deleted in the wiki: nothing is written, and it is looked for
    /// again at every check (restored, the section follows its messages as before).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub away: bool,
    /// The section as last seen (`minutes::exact` of its text) and when the page was last
    /// read for it: a change by people is noticed without an event (`SECTION_CHECK_EVERY`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<DateTime<Utc>>,
    /// Writes Outline did not apply although the page had just been read (its patch found
    /// no such text): after [`SECTION_MISSES`] this change is given up and said.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub misses: u32,
    /// A copy of its own from before, moved into the page by `!minutes migrate apply`: archived
    /// once the section is written (until then listed by `!minutes migrate`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_copy: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    /// A filing from before: `former::fingerprint` of its copy as the wiki gave it back after
    /// the bot's last write (`!minutes migrate` moves only a copy that still reads so).
    #[serde(default)]
    pub written: Option<u64>,
    /// The section is the page's own text now (people dissolved it, or the page was archived
    /// or deleted): the bot writes it no more.
    #[serde(default)]
    pub adopted: bool,
    /// An edit came after that: the admins hear of it once.
    #[serde(default)]
    pub adopted_due: bool,
    #[serde(default)]
    pub adopted_told: Step,
    /// The messages, in the order they were posted.
    #[serde(default)]
    pub messages: Vec<Taken>,
    /// What was last read from them.
    #[serde(default)]
    pub read: Read,
    /// What of `read` is in the plenum's lists (decisions, open tasks, carried topics): set by
    /// the meeting's close, and by every apply after it. None: nothing yet.
    #[serde(default)]
    pub applied: Option<Read>,
    /// The link `applied` is filed under in the plenum's lists (the meeting's page, else the
    /// copy).
    #[serde(default)]
    pub applied_link: Option<String>,
    /// The decisions as last written into the decision list.
    #[serde(default)]
    pub listed: Option<Vec<String>>,
    /// Not read any more: set once the minutes were applied, so an image from before the
    /// one-page minutes (a rollback) appends no line linking a copy to the closed page.
    #[serde(default)]
    pub noted_on_page: bool,
    /// Something is still to do (a write, a reaction, a reply, an apply): tried every tick.
    #[serde(default)]
    pub pending: bool,
    /// When a message was last taken, changed, withdrawn, taken again or moved: the meeting
    /// closes once that is an hour ago. None (a file from before): long ago.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_at: Option<DateTime<Utc>>,
}

impl Filing {
    pub fn new(day: chrono::NaiveDate) -> Self {
        Self {
            day,
            doc_id: uuid::Uuid::new_v4().to_string(),
            created: false,
            page: None,
            day_page: false,
            pairs: Vec::new(),
            writing: None,
            notice: None,
            ahead: false,
            skipped: Vec::new(),
            unwritten: false,
            left: false,
            left_of: Vec::new(),
            listing: None,
            away: false,
            seen: None,
            checked_at: None,
            misses: 0,
            old_copy: None,
            url: None,
            title: None,
            written: None,
            adopted: false,
            adopted_due: false,
            adopted_told: Step::default(),
            messages: Vec::new(),
            read: Read::default(),
            applied: None,
            applied_link: None,
            listed: None,
            noted_on_page: false,
            pending: true,
            changed_at: None,
        }
    }

    /// The messages not withdrawn.
    pub fn active(&self) -> impl Iterator<Item = &Taken> {
        self.messages.iter().filter(|t| t.withdrawn.is_none())
    }

    pub fn has_active(&self) -> bool {
        self.active().next().is_some()
    }

    /// A filing from before the minutes were a section of the page: its copy is a document
    /// of its own, which the bot no longer writes (`!minutes migrate` moves it).
    pub fn has_own_copy(&self) -> bool {
        self.created && self.page.is_none()
    }
}

/// A write of the chat minutes' section under way: the section's minutes and its notice.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Writing {
    pub merged: crate::merge::Merged,
    pub notice: String,
    /// The withdrawn messages (events) whose lines people had changed this write moves under
    /// the withdrawn notice: a write whose answer was lost still says so in their threads
    /// (`Filing::left_of`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_of: Vec<String>,
}

/// Patches of the section Outline did not apply before the change waits for the next check
/// of the section.
pub const SECTION_MISSES: u32 = 3;

/// A message taken as minutes.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Taken {
    /// The message (an edit keeps this ID).
    pub event: String,
    /// The thread root to answer in.
    pub thread: String,
    pub sender: String,
    pub sender_name: String,
    /// Who answered it with `!minutes`, if not the sender.
    #[serde(default)]
    pub taken_by: Option<String>,
    pub posted_at: DateTime<Utc>,
    /// The text as last seen, and when that version was sent: an older edit never replaces a
    /// newer one.
    pub text: String,
    pub text_at: DateTime<Utc>,
    #[serde(default)]
    pub withdrawn: Option<Withdrawn>,
    #[serde(default)]
    pub reaction: Step,
    /// The reaction's event, to take it back when the message is withdrawn with `undo` (an
    /// older file has none: that reaction stays).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reaction_event: Option<String>,
    #[serde(default)]
    pub receipt: Step,
    /// The thread reply, to edit it.
    #[serde(default)]
    pub receipt_message: Option<LinkMessage>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Withdrawn {
    /// Deleted in the room.
    Deleted,
    /// `!minutes undo`.
    Undone,
    /// Moved to another meeting (`!minutes <day>` as a reply).
    Moved,
}

/// What was read from chat minutes (`minutes::read`).
#[derive(Serialize, Deserialize, Default, Debug, Clone, PartialEq)]
pub struct Read {
    #[serde(default)]
    pub decisions: Vec<String>,
    #[serde(default)]
    pub tasks: Vec<String>,
    #[serde(default)]
    pub postponed: Vec<String>,
    #[serde(default)]
    pub done: Vec<String>,
}

impl Read {
    /// Both, each entry once.
    pub fn union(&self, other: &Read) -> Read {
        let join = |a: &[String], b: &[String]| {
            let mut out = a.to_vec();
            for x in b {
                if !out.contains(x) {
                    out.push(x.clone());
                }
            }
            out
        };
        Read {
            decisions: join(&self.decisions, &other.decisions),
            tasks: join(&self.tasks, &other.tasks),
            postponed: join(&self.postponed, &other.postponed),
            done: join(&self.done, &other.done),
        }
    }
}

impl PlenumMinutes {
    /// The oldest filings beyond [`KEEP_FILINGS`] go (never one with work left), and takes
    /// older than a day.
    pub fn prune(&mut self, now: DateTime<Utc>) {
        while self.filings.len() > KEEP_FILINGS {
            let Some(oldest) = (self.filings.iter())
                .filter(|(_, f)| !f.pending)
                .min_by_key(|(_, f)| f.day)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            self.filings.remove(&oldest);
        }
        self.taken
            .retain(|at| now - *at < chrono::Duration::days(1));
    }
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[derive(Serialize, Deserialize, Default, Debug)]
pub struct PlenumState {
    #[serde(default)]
    pub collection_id: Option<String>,
    #[serde(default)]
    pub template_doc_id: Option<String>,
    #[serde(default)]
    pub decisions_doc_id: Option<String>,
    /// The overview the bot keeps up to date, the rules people keep, and the document the
    /// protocols are filed under.
    #[serde(default)]
    pub overview_doc_id: Option<String>,
    #[serde(default)]
    pub rules_doc_id: Option<String>,
    #[serde(default)]
    pub protocols_doc_id: Option<String>,
    /// An example of finished minutes, to show how they are written.
    #[serde(default)]
    pub example_doc_id: Option<String>,
    /// The documents' paths in the wiki (`/doc/…`), by role: overview, rules, protocols,
    /// decisions, template.
    #[serde(default)]
    pub urls: BTreeMap<String, String>,
    /// The fingerprint (`former::fingerprint`) of the bot's text in each of its documents
    /// (by document ID): a document that still has it is the bot's, renewed when the bot's
    /// text changes.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub written: BTreeMap<String, u64>,
    /// The overview's text as last written (it is only written when it changes).
    #[serde(default)]
    pub overview_text: Option<String>,
    /// The open pages (document IDs) as last pinned in the collection (pinned again only when
    /// they change: a pin someone removed stays removed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<Vec<String>>,
    /// When the collection, its access and its documents were last checked.
    #[serde(default)]
    pub area_checked: Option<DateTime<Utc>>,
    /// The open tasks of the last closed protocol: they go into the next one.
    #[serde(default)]
    pub open_tasks: Vec<Carried>,
    /// The meeting `open_tasks` are from: a meeting closed later but held earlier (two close
    /// together) does not replace them.
    #[serde(default)]
    pub open_tasks_from: Option<MeetingKey>,
    /// The latest decisions (newest last), for the overview.
    #[serde(default)]
    pub decisions: Vec<Carried>,
    /// The open tasks of closed meetings whose minutes did not go into the chat (link only,
    /// confidential), as read from them. They come along to the next minutes like any task;
    /// a later meeting's summary leaves out every task that contains one of them.
    #[serde(default)]
    pub withheld_tasks: Vec<String>,
    /// The calendar's occurrences as last read (kept while the calendar cannot be read).
    #[serde(default)]
    pub occurrences: Vec<Occurrence>,
    /// When the calendar was last read; None: never (nothing is known about the dates yet).
    #[serde(default)]
    pub calendar_read: Option<DateTime<Utc>>,
    /// The calendar was made anew (it was missing): its reads count only once it has events.
    #[serde(default)]
    pub calendar_remade: bool,
    /// Agenda items sent before the next protocol existed; they go into it.
    #[serde(default)]
    pub pending_tops: Vec<Top>,
    /// Topics of a closed or cancelled page that were not reached, waiting for the next page
    /// (they go into it when it is made, or at once if it is made already, and are dropped
    /// from here then).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_topics: Vec<CarriedTopic>,
    /// Tasks a chat minutes' done line closed, as the image before scoped entries kept them
    /// (no pages they are for): no longer read, kept for a rollback.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub done_tasks: Vec<String>,
    /// Tasks closed while later pages were open already (a chat minutes' done line, or a close
    /// that resolved them): those pages' unticked copies do not open them again. Each goes
    /// once those pages are closed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub done_for_open_pages: Vec<DoneTask>,
    /// "<Name>: Chat template", the fill-in template for chat minutes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_template_doc_id: Option<String>,
    /// By the calendar occurrence's ID.
    #[serde(default)]
    pub meetings: BTreeMap<String, Meeting>,
}

/// A topic carried onto the next page (docs/PLENUM-PAGES.md §4.4).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CarriedTopic {
    /// The block's heading line (a page that has it has the topic already).
    pub heading: String,
    /// The Markdown that goes into the page.
    pub block: String,
    /// The meeting it comes from, and what of that one went into the room: a meeting that
    /// receives it shares no more than that.
    pub from: MeetingKey,
    pub publication: Publication,
    /// The page it was written onto (its document ID): not seen there at the next tick, it is
    /// dropped (a page whose topics the bot cannot read would get it at every tick).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub written_to: Option<String>,
}

/// A task closed for the pages open when it was closed: those of meetings that start at
/// most `until` (the latest of them then).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DoneTask {
    pub text: String,
    pub until: MeetingKey,
}

/// The message with a page's link (`messages quiet` edits it when the meeting moves or is
/// cancelled).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct LinkMessage {
    pub event: String,
    pub text: String,
    /// Edits sent (each its own transaction).
    #[serde(default)]
    pub edits: u32,
}

/// A task or a decision from a closed protocol: its text, the meeting's day and protocol.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Carried {
    pub text: String,
    pub date: chrono::NaiveDate,
    #[serde(default)]
    pub link: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Top {
    pub text: String,
    pub by: String,
    pub at: DateTime<Utc>,
}

/// One meeting and how far its protocol got.
#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct Meeting {
    /// Chosen before the document is created, so a restart finds it instead of creating a
    /// second one.
    pub doc_id: String,
    #[serde(default)]
    pub created: bool,
    /// The document's path in Outline (`/doc/…`).
    #[serde(default)]
    pub url: Option<String>,
    /// The message that the meeting starts: the one message the bot sends into the room by
    /// itself. Done also when it was left out (no page in time, or the start was missed).
    #[serde(default)]
    pub started: Step,
    /// The message with the page's link and the reminder before the start, as earlier
    /// versions sent them (kept for their state: a reminder that went out stands for the
    /// start's message, and a version before this one reads its own fields).
    #[serde(default)]
    pub announce: Step,
    #[serde(default)]
    pub remind: Step,
    #[serde(default)]
    pub close: Close,
    /// The meeting ended before the bot got to prepare it (it was down): nothing happens.
    #[serde(default)]
    pub skipped: bool,
    /// When it starts and ends (local), as the calendar says now.
    #[serde(default)]
    pub start: Option<MeetingKey>,
    #[serde(default)]
    pub end: Option<chrono::NaiveDateTime>,
    /// The protocol's title as made (it follows a move).
    #[serde(default)]
    pub title: Option<String>,
    /// Gone from the calendar before it began: no protocol steps any more (it comes back if
    /// the occurrence does).
    #[serde(default)]
    pub cancelled: bool,
    #[serde(default)]
    pub cancel_notice: Step,
    /// Moved in the calendar after it was announced: the new announcement says from when.
    #[serde(default)]
    pub moved_from: Option<MeetingKey>,
    /// The room was told about it (announced, or told it is cancelled) and then it moved or
    /// came back: announced again right away, not only `prepare_days` before.
    #[serde(default)]
    pub announce_again: bool,
    /// What of its minutes goes into the room, as set in the chat (`!minutes confidential`);
    /// None: the plenum's `publication`. Every step reads it when it sends, so a change
    /// reaches the steps still to come, after a failed try or a restart too.
    #[serde(default)]
    pub publication: Option<Publication>,
    /// Who set `publication`: they may take it back.
    #[serde(default)]
    pub publication_by: Option<String>,
    /// The link message, once posted (with `post`; an older image's has none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<LinkMessage>,
    /// The fill-in template for chat minutes, posted after the reminder.
    #[serde(default)]
    pub template: Step,
    /// That message, to shorten it once the minutes are filed or the meeting is closed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_message: Option<LinkMessage>,
}

/// A message that is sent once: its transaction ID, then whether it went out.
#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct Step {
    #[serde(default)]
    pub txn: Option<String>,
    #[serde(default)]
    pub done: bool,
}

impl Step {
    /// The transaction ID to send with (created and kept on the first call).
    pub fn txn(&mut self) -> String {
        self.txn
            .get_or_insert_with(|| format!("plenum-{}", uuid::Uuid::new_v4()))
            .clone()
    }
}

/// A closed meeting's page as the plenum's lists and the room last followed it: the page
/// stays the minutes after its close (PLENUM-PAGES.md §15).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Followed {
    /// The decisions and open tasks the page itself has (without its chat minutes), as they
    /// are in the plenum's lists.
    #[serde(default)]
    pub decisions: Vec<String>,
    #[serde(default)]
    pub tasks: Vec<String>,
    /// Open tasks on the page that its close did not take as open (closed in the chat, or
    /// on a later page): not taken as new when the page is read again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden: Vec<String>,
    /// What the page said then (`minutes::exact` of its decisions, open tasks and topics).
    /// None: not compared with the page yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied: Option<u64>,
    /// The page says something else: what, and since when it was seen so. Followed once it
    /// has said the same for a while (people are still writing).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub differs: Option<(u64, DateTime<Utc>)>,
    /// When the lists or the room's message last followed the page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub followed_at: Option<DateTime<Utc>>,
}

/// The bot's result box on a meeting's page, as the bot knows it (`result_box.rs`). The page
/// is people's: the box is the bot's only while it reads as the bot wrote it.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
pub struct OwnBox {
    /// The box the bot wrote and then saw on the page (`merge::stamp`, the same after
    /// Outline's round trip); None: none of the bot's is there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub written: Option<u64>,
    /// A write the bot has not seen on the page yet. Kept before the write goes out: an
    /// answer that is lost, or a restart, leaves no box behind the bot does not know.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writing: Option<BoxWrite>,
    /// Writes in a row that were not on the page afterwards.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub attempts: u32,
    /// What the minutes give that the box does not show yet (the stamp of that box, None:
    /// no box), and since when they do: a change is written once it has settled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wanted: Option<(Option<u64>, DateTime<Utc>)>,
    /// The bot leaves the page's box alone from now on, and why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left: Option<BoxLeft>,
}

/// A write of the result box under way ([`OwnBox::writing`]).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BoxWrite {
    /// The box that reads so (`merge::stamp`) goes onto the page.
    Put(u64),
    /// The box comes off the page: the minutes have no decision any more.
    Remove,
}

/// Why the bot leaves a page's result box alone ([`OwnBox::left`]).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BoxLeft {
    /// People changed the bot's box.
    Changed,
    /// People took the bot's box off the page.
    Removed,
    /// The page has a result box the bot never wrote.
    Theirs,
    /// The page has more than one.
    Several,
    /// The bot's writes did not stay on the page.
    Lost,
}

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct Close {
    /// Someone said `!minutes done`: close at the next tick, whatever the time.
    #[serde(default)]
    pub requested: bool,
    #[serde(default)]
    pub decisions_saved: bool,
    /// The open tasks went into the next protocol made already (`carry_tasks_on`).
    #[serde(default)]
    pub tasks_carried: bool,
    /// The topics not reached were read into `open_topics`.
    #[serde(default)]
    pub topics_read: bool,
    /// The close is past its result box: the box is on the page (seen there at a tick after
    /// it was written), or there is none to write, or the bot leaves the page's alone.
    #[serde(default)]
    pub result_box: bool,
    /// Not counted any more ([`OwnBox::attempts`]); kept as a version before wrote it.
    #[serde(default)]
    pub box_attempts: u32,
    /// The result box a version before 2026-12-19 wrote (`merge::stamp`): decisions, topics
    /// and tasks in one. While the page's box still reads so it is that version's, and is
    /// replaced by the decisions' box when the page's minutes change (`result_box.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub box_written: Option<u64>,
    /// The result box of this version (the decisions, `[pages.plenum.<key>]
    /// decision_summary`). None: the meeting was closed by a version before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decisions_box: Option<OwnBox>,
    /// Not read any more: the bot makes no PDFs (removed on 2026-12-03). What an image from
    /// before recorded about a meeting's PDF (attached, linked on the page, posted in the
    /// room, given up) is kept and written back as it was read. An image from before, back
    /// after a rollback, goes on with a close it had left unfinished: without these fields it
    /// would not know its PDF made, attach a second file, append a second link line to the
    /// page and post the file into the room once more.
    #[serde(default)]
    pub pdf_url: Option<String>,
    #[serde(default)]
    pub pdf_linked: bool,
    #[serde(default)]
    pub pdf_attempts: u32,
    #[serde(default)]
    pub pdf_failed: bool,
    #[serde(default)]
    pub pdf_room: Step,
    #[serde(default)]
    pub pdf_room_attempts: u32,
    #[serde(default)]
    pub pdf_room_failed: bool,
    #[serde(default)]
    pub summary: Step,
    #[serde(default)]
    pub done: bool,
    /// Waiting for chat minutes: when the page was last read for a result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_checked: Option<DateTime<Utc>>,
    /// The one reminder that no minutes came.
    #[serde(default)]
    pub nudge: Step,
    /// The minutes went into the room (`full`): the message's event, for the page's note
    /// that says when and links it (PLENUM-PAGES.md §13).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published: Option<String>,
    /// When it was sent, and whether it was the summary (decisions and tasks) rather than
    /// the minutes in full.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub published_summary: bool,
    /// That note is on the page.
    #[serde(default)]
    pub published_noted: bool,
    /// The text of that message as the room has it (`minutes::exact`, before names become
    /// mentions): the message is edited when the page says something else later.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_text: Option<u64>,
    /// When the message was last edited to follow the page, and the time the page's note
    /// shows for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_updated: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_updated_noted: Option<DateTime<Utc>>,
    /// The page after the close (PLENUM-PAGES.md §15). None: closed by a version that did not
    /// follow pages; following starts from the page as it reads at the first check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<Followed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_checked_at: Option<DateTime<Utc>>,
}

impl PlenumState {
    /// Forget the oldest finished meetings beyond [`KEEP_MEETINGS`].
    pub fn prune(&mut self) {
        while self.meetings.len() > KEEP_MEETINGS {
            let Some(oldest) = self
                .meetings
                .iter()
                .filter(|(_, m)| m.close.done || m.skipped || m.cancelled)
                .min_by_key(|(_, m)| m.start)
                .map(|(id, _)| id.clone())
            else {
                break;
            };
            self.meetings.remove(&oldest);
        }
        if self.done_tasks.len() > KEEP_DONE {
            self.done_tasks.drain(..self.done_tasks.len() - KEEP_DONE);
        }
        // a done task whose pages are all closed has nothing left to do
        let meetings = &self.meetings;
        self.done_for_open_pages.retain(|d| {
            meetings.values().any(|m| {
                m.created
                    && !m.close.done
                    && !m.cancelled
                    && !m.skipped
                    && m.start.is_some_and(|s| s <= d.until)
            })
        });
        if self.withheld_tasks.len() > KEEP_WITHHELD {
            self.withheld_tasks
                .drain(..self.withheld_tasks.len() - KEEP_WITHHELD);
        }
        if self.decisions.len() > KEEP_DECISIONS {
            self.decisions
                .drain(..self.decisions.len() - KEEP_DECISIONS);
        }
    }
}

/// Where the rooms' settings are kept, beside the state.
pub fn settings_path(state: &Path) -> std::path::PathBuf {
    state.with_file_name("settings.json")
}

/// Where the chat minutes are kept, beside the state.
pub fn minutes_path(state: &Path) -> std::path::PathBuf {
    state.with_file_name("minutes.json")
}

impl State {
    pub async fn load(path: &Path) -> Result<Self> {
        let mut st: Self = mxbot_common::persist::load_json_or_default(path).await?;
        st.settings = mxbot_common::persist::load_json_or_default(&settings_path(path)).await?;
        st.minutes = mxbot_common::persist::load_json_or_default(&minutes_path(path)).await?;
        Ok(st)
    }

    /// `state.json` first, `minutes.json` last: a save that stops in between leaves the lists
    /// ahead of what the chat minutes say is applied (applied again, nothing twice), never
    /// behind it (a change that would never be made).
    pub async fn save(&self, path: &Path) -> Result<()> {
        mxbot_common::persist::save_json_atomic(path, self).await?;
        mxbot_common::persist::save_json_atomic(&settings_path(path), &self.settings).await?;
        mxbot_common::persist::save_json_atomic(&minutes_path(path), &self.minutes).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A filing as `b320999` (the copy documents) saved it: loaded by this version it is a
    /// copy of its own, left to `!minutes migrate`; its old fields go at the next save.
    #[test]
    fn a_filing_from_before_the_one_page_minutes_is_a_copy_of_its_own() {
        let old = serde_json::json!({
            "day": "2026-11-15",
            "doc_id": "copy-1",
            "created": true,
            "url": "/doc/house-plenum-2026-11-15-chat-minutes",
            "title": "House plenum 2026-11-15: Chat minutes",
            "written": 42,
            "sent": 7,
            "trying": 9,
            "adopted": false,
            "adopted_due": false,
            "adopted_told": {"txn": null, "done": false},
            "messages": [{
                "event": "$m1", "thread": "$m1", "sender": "@anna:example.org",
                "sender_name": "Anna", "posted_at": "2026-11-16T09:00:00Z",
                "text": "Protokoll\nBeschluss: x", "text_at": "2026-11-16T09:00:00Z",
                "reaction": {"txn": "t1", "done": true},
                "receipt": {"txn": "t2", "done": true},
                "receipt_message": {"event": "$re", "text": "📥 Filed", "edits": 0}
            }],
            "read": {"decisions": ["x"]},
            "applied": null,
            "listed": null,
            "noted_on_page": true,
            "pending": false
        });
        let f: Filing = serde_json::from_value(old).unwrap();
        assert!(f.has_own_copy() && f.has_active());
        assert!(f.page.is_none() && f.pairs.is_empty() && f.writing.is_none());
        assert!(!f.adopted && !f.ahead && f.old_copy.is_none());
        assert_eq!(f.written, Some(42));
        let again = serde_json::to_value(&f).unwrap();
        assert!(again.get("sent").is_none() && again.get("trying").is_none());
        // a withdrawn one (b320999 made a fresh filing then: not created) is nothing to move
        let mut done = f.clone();
        done.created = false;
        assert!(!done.has_own_copy());
    }

    #[tokio::test]
    async fn the_state_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        let mut st = State::default();
        let p = st.plenums.entry("house".into()).or_default();
        let key = "plenum-1#2026-11-01".to_owned();
        let mut m = Meeting {
            doc_id: "d1".into(),
            created: true,
            start: Some("2026-11-01 19:00".parse().unwrap()),
            ..Default::default()
        };
        let txn = m.announce.txn();
        p.meetings.insert(key.clone(), m);
        st.save(&path).await.unwrap();

        let back = State::load(&path).await.unwrap();
        let p = &back.plenums["house"];
        assert_eq!(p.meetings[&key].announce.txn.as_deref(), Some(txn.as_str()));
        assert!(p.meetings[&key].created);
        assert_eq!(
            p.meetings[&key].start.unwrap().to_string(),
            "2026-11-01 19:00"
        );
    }

    #[test]
    fn a_state_from_before_publication_settings_shares_as_before() {
        let json = r#"{"plenums":{"house":{"meetings":{"m1":{"doc_id":"d1","created":true}}}}}"#;
        let st: State = serde_json::from_str(json).unwrap();
        let ps = &st.plenums["house"];
        assert_eq!(ps.meetings["m1"].publication, None, "the plenum's default");
        assert!(ps.withheld_tasks.is_empty());
        let mut m = Meeting {
            publication: Some(Publication::Confidential),
            ..Default::default()
        };
        m.publication_by = Some("@anna:x".into());
        let back: Meeting = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
        assert_eq!(back.publication, Some(Publication::Confidential));
        assert_eq!(back.publication_by.as_deref(), Some("@anna:x"));
    }

    #[test]
    fn a_state_from_before_the_directory_change_still_reads() {
        // keyed by the old provider's ids, with the link requests and asks of then
        let st: State = serde_json::from_str(
            r#"{"plenums":{},
                "people":{"asked":{"u-1":{"times":1,"last":"2026-10-31T10:00:00Z"}},
                          "invalid":["u-1"],"handover":{"u-1":"@anna:matrix.org"}},
                "link_requests":{"k":{"person":"u-1"}},
                "stays":{"u-1":{"until":"2026-12-31","stages":["soon"]}}}"#,
        )
        .unwrap();
        assert!(st.people.invalid.contains("u-1"));
        assert_eq!(st.stays.len(), 1);
    }

    #[tokio::test]
    async fn the_chat_minutes_are_a_file_of_their_own() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        // a state from before: no minutes.json
        std::fs::write(&path, r#"{"plenums":{"house":{"meetings":{}}}}"#).unwrap();
        let mut st = State::load(&path).await.unwrap();
        assert!(st.minutes.plenums.is_empty());
        let day = chrono::NaiveDate::from_ymd_opt(2026, 11, 15).unwrap();
        let mut f = Filing::new(day);
        f.messages.push(Taken {
            event: "$e1".into(),
            thread: "$e1".into(),
            sender: "@anna:example.org".into(),
            sender_name: "Anna".into(),
            taken_by: None,
            posted_at: "2026-11-16T10:00:00Z".parse().unwrap(),
            text: "Minutes".into(),
            text_at: "2026-11-16T10:00:00Z".parse().unwrap(),
            withdrawn: None,
            reaction: Step::default(),
            reaction_event: None,
            receipt: Step::default(),
            receipt_message: None,
        });
        st.minutes
            .plenums
            .entry("house".into())
            .or_default()
            .filings
            .insert("day:2026-11-15".into(), f);
        st.save(&path).await.unwrap();
        let state_json = std::fs::read_to_string(&path).unwrap();
        assert!(!state_json.contains("filings"), "{state_json}");

        // an older image: reads state.json only and writes it back
        let old: serde_json::Value = serde_json::from_str(&state_json).unwrap();
        mxbot_common::persist::save_json_atomic(&path, &old)
            .await
            .unwrap();
        let back = State::load(&path).await.unwrap();
        let f = &back.minutes.plenums["house"].filings["day:2026-11-15"];
        assert_eq!(f.messages[0].event, "$e1");
        assert_eq!(f.day, day);
    }

    #[test]
    fn a_state_from_before_chat_minutes_has_none_of_them() {
        let json =
            r#"{"plenums":{"house":{"meetings":{"m1":{"doc_id":"d1","close":{"done":true}}}}}}"#;
        let st: State = serde_json::from_str(json).unwrap();
        let ps = &st.plenums["house"];
        assert!(ps.done_tasks.is_empty() && ps.chat_template_doc_id.is_none());
        let m = &ps.meetings["m1"];
        assert!(m.close.wait_checked.is_none() && !m.close.nudge.done && !m.template.done);
        let back = serde_json::to_string(&st).unwrap();
        assert!(
            !back.contains("done_tasks") && !back.contains("wait_checked"),
            "{back}"
        );
    }

    /// A close as `b320999` saved it, with what it recorded about the PDF: this version
    /// loads it and writes those fields back as they were (it makes no PDFs and never reads
    /// them; an image from before, back after a rollback, finds its PDF made).
    #[test]
    fn a_close_from_before_the_pdfs_went_loads_and_keeps_what_it_says_about_the_pdf() {
        let pdf = serde_json::json!({
            "pdf_url": "/api/attachments.redirect?id=att-1",
            "pdf_linked": true,
            "pdf_attempts": 2,
            "pdf_failed": false,
            "pdf_room": {"txn": "plenum-t1", "done": true},
            "pdf_room_attempts": 1,
            "pdf_room_failed": true,
        });
        let mut close = serde_json::json!({
            "requested": false, "decisions_saved": true, "tasks_carried": true,
            "topics_read": true, "result_box": true, "box_attempts": 1,
            "summary": {"txn": "plenum-t2", "done": false}, "done": false,
        });
        (close.as_object_mut().unwrap()).extend(pdf.as_object().unwrap().clone());
        let old = serde_json::json!({"plenums": {"house": {"meetings": {"m1": {
            "doc_id": "d1", "created": true, "start": "2026-11-01 19:00", "close": close,
        }}}}});
        let st: State = serde_json::from_value(old).unwrap();
        let c = &st.plenums["house"].meetings["m1"].close;
        assert!(c.decisions_saved && c.result_box && !c.summary.done && !c.done);
        let back = serde_json::to_value(&st).unwrap();
        let written = &back["plenums"]["house"]["meetings"]["m1"]["close"];
        for (name, value) in pdf.as_object().unwrap() {
            assert_eq!(&written[name], value, "{name}");
        }
        // a meeting closed by this version: nothing about a PDF but the fields' defaults
        let new = serde_json::to_value(Close::default()).unwrap();
        assert!(new["pdf_url"].is_null() && new["pdf_linked"] == false);
        assert!(new["pdf_room"]["done"] == false && new["pdf_failed"] == false);
    }

    #[test]
    fn a_transaction_id_is_made_once() {
        let mut s = Step::default();
        assert_eq!(s.txn(), s.txn());
    }

    #[test]
    fn pruning_keeps_open_meetings() {
        let mut p = PlenumState::default();
        let start = chrono::NaiveDate::from_ymd_opt(2020, 1, 1).unwrap();
        for i in 0..(KEEP_MEETINGS + 5) {
            let day = start + chrono::Duration::days(i as i64);
            let mut m = Meeting {
                start: Some(MeetingKey(day.and_hms_opt(19, 0, 0).unwrap())),
                ..Default::default()
            };
            m.close.done = i != 0; // the oldest is still open
            p.meetings.insert(
                MeetingKey(day.and_hms_opt(19, 0, 0).unwrap()).to_string(),
                m,
            );
        }
        p.prune();
        assert_eq!(p.meetings.len(), KEEP_MEETINGS);
        assert!(
            !p.meetings.values().next().unwrap().close.done,
            "the open one stays"
        );
    }
}
