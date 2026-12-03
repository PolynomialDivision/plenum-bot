//! Minutes from the chat (docs/CHAT-MINUTES.md): a message that is minutes is taken, written
//! as a section onto the meeting's page (one page per meeting, whichever way its minutes came),
//! followed when it is edited or deleted, and read for decisions, tasks and postponed topics. The engine's steps for it, in an `impl`
//! of their own; the engine calls them from its tick, its close and its commands.
//!
//! As everywhere in the bot, every step saves before its side effect: the page chosen and the
//! text being written before the write, each transaction ID before it is sent. What is left to do is marked
//! (`Filing::pending`) and tried again at every tick, so a wiki or a homeserver that fails
//! holds nothing up for good and a restart repeats nothing.

use super::*;
use crate::merge;
use crate::{
    commands::When,
    minutes::{self, Receipt},
    state::{DoneTask, Filing, PlenumState, Read, Taken, Withdrawn},
};

/// What the filing's messages say (CHAT-MINUTES.md §5).
fn messages_read(f: &Filing) -> Read {
    (f.active())
        .map(|t| minutes::read(&t.text))
        .fold(Read::default(), |all, r| all.union(&r))
}

/// The reaction to a message that was filed.
pub const FILED: &str = "📥";

/// Messages taken per plenum and day at most (a bridge or a loop cannot flood the wiki).
const TAKES_A_DAY: usize = 10;

/// A meeting waiting for chat minutes reads its page for a result at most this often.
const WAIT_CHECK_EVERY: Duration = Duration::minutes(15);

/// Chat minutes close their meeting once they have not changed for this long (the first
/// version of a message is rarely the last).
pub(super) const QUIET: Duration = Duration::minutes(60);

/// What `!minutes migrate` did (or would do) with one filing: the line for the answer.
enum Migration {
    Moved(String),
    Conflict(String),
}

/// How the automatic template message starts once it is shortened.
const TEMPLATE_SHORT: &str = "📋 Template for";

const OFF: &str = "Minutes from the chat are not switched on for this bot (`[minutes] from_chat`): write them on the meeting's page in the wiki.";

const ADOPTED: &str = "✏️ The minutes are no section of their wiki page any more (the section was dissolved there), so the page is the minutes now: edits of this message no longer reach the wiki.";

/// Said once when a message changes while its minutes' page is archived or deleted.
const AWAY: &str = "⚠️ The wiki page of these minutes is archived or deleted, so this edit is not in the wiki. It still counts for the plenum's lists, and when the page is restored within 30 days I carry it in.";

/// Said once when a message changes whose minutes are still a document of their own from
/// before the one-page minutes (CHAT-MINUTES.md §11): the bot no longer writes those.
const LEGACY: &str = "📦 These minutes are still a wiki document of their own, from before minutes became a part of the meeting's page. Edits of this message reach the plenum's lists, but not that document, until an admin moves it into the page (`!minutes migrate` in a direct chat with me).";

/// How often the page of chat minutes is read for changes people made to their section, and
/// for how long after the minutes' last change.
const SECTION_CHECK_EVERY: Duration = Duration::minutes(15);
const SECTION_WATCH: Duration = Duration::days(30);

/// A message in a plenum's room as the bot needs it (main.rs reads it from the event).
#[derive(Clone, Debug)]
pub struct ChatMessage {
    pub event: String,
    /// The thread root to answer in.
    pub thread: String,
    pub sender: OwnedUserId,
    pub sender_name: String,
    /// The text, without a reply's fallback and without a leading `!minutes` line.
    pub body: String,
    pub sent_at: DateTime<Utc>,
}

/// The messages a command is about.
#[derive(Default)]
pub struct Origin {
    /// The command's own message (`!minutes` and a line break: it is the minutes).
    pub this: Option<ChatMessage>,
    /// The message the command answers.
    pub replied: Option<ChatMessage>,
}

/// Where minutes are from, for the plenum's lists: their day, the meeting they follow (the
/// pages after it take what they add), the link the lists show, how much of them is shared.
pub(super) struct Place<'a> {
    pub day: chrono::NaiveDate,
    pub from: MeetingKey,
    pub link: &'a str,
    pub shared: Publication,
}

/// `tasks` closed for the pages open now, up to the one at `until` (`done_for_open_pages`).
pub(super) fn remember_done(ps: &mut PlenumState, tasks: Vec<String>, until: MeetingKey) {
    for text in tasks {
        let done = DoneTask { text, until };
        if !ps.done_for_open_pages.contains(&done) {
            ps.done_for_open_pages.push(done);
        }
    }
}

fn day_key(day: NaiveDate) -> String {
    format!("day:{day}")
}

/// The filing `key` of plenum `p` (it must exist).
fn filing<'a>(st: &'a mut State, p: &Plenum, key: &str) -> &'a mut Filing {
    st.minutes
        .plenums
        .get_mut(&p.key)
        .and_then(|pm| pm.filings.get_mut(key))
        .expect("the filing is in the store")
}

/// The day of `when` not after `today` (without a year: this year's, else last year's).
fn when_day(when: When, today: NaiveDate) -> Option<NaiveDate> {
    match when.year {
        Some(y) => NaiveDate::from_ymd_opt(y, when.month, when.day).filter(|d| *d <= today),
        None => [today.year(), today.year() - 1]
            .into_iter()
            .filter_map(|y| NaiveDate::from_ymd_opt(y, when.month, when.day))
            .find(|d| *d <= today),
    }
}

use chrono::Datelike;

impl<W: Wiki, C: Chat> Engine<W, C> {
    /// A message in a plenum's room that is no command (main.rs): taken when it is minutes
    /// (CHAT-MINUTES.md §3). Not for the bot's own messages, `[members] keep` or a replay (main.rs).
    pub async fn message(&self, room: &RoomId, m: ChatMessage, now: DateTime<Utc>) {
        if !self.minutes.from_chat || !minutes::is_minutes(&m.body) {
            return;
        }
        if self.keep.contains(&m.sender) || self.me.as_ref() == Some(&m.sender) {
            return;
        }
        let mut st = self.state.lock().await;
        let here = self.plenums_in(room);
        let named: Vec<&&Plenum> = here
            .iter()
            .filter(|p| here.len() == 1 || minutes::names_plenum(&m.body, &p.key, &p.name))
            .collect();
        let base = match named.as_slice() {
            [one] => (**one).clone(),
            _ if here.is_empty() => return,
            _ => {
                // several plenums and the first line names none: asked once
                let text = format!(
                    "📥 Minutes for which plenum? Answer the message with `!minutes <key>`. {}",
                    self.keys_hint(room)
                );
                let txn = format!("plenum-which-{}", m.event);
                if let Err(e) = self
                    .chat
                    .reply(room, &m.thread, &m.event, &text, &txn)
                    .await
                {
                    warn!("Asking which plenum minutes are for: {e:#}");
                }
                return;
            }
        };
        let p = self.effective(&st, &base);
        if self.find_taken(&st, &p, &m.event).is_some() {
            return; // delivered twice
        }
        let event = m.event.clone();
        let thread = m.thread.clone();
        match self.take(&mut st, &p, m, None, None, now).await {
            Ok(_) => {}
            Err(why) => {
                info!(plenum = %p.key, %event, "Minutes not taken");
                let txn = format!("plenum-refused-{event}");
                if let Err(e) = self.chat.reply(room, &thread, &event, &why, &txn).await {
                    warn!("Saying why minutes are not taken: {e:#}");
                }
            }
        }
    }

    /// [`Self::edited_in_thread`] of a message that is its thread's root.
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub async fn edited(
        &self,
        room: &RoomId,
        target: &str,
        sender: &UserId,
        sender_name: &str,
        body: &str,
        sent_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) {
        (self.edited_in_thread(room, target, None, sender, sender_name, body, sent_at, now)).await
    }

    /// An edit of message `target` (main.rs; its new text, not the fallback). A taken
    /// message follows it when it is its sender's and newer than the version kept; one not
    /// taken that becomes minutes is taken, under the original's ID, and answered in the
    /// original's thread (`thread`; None: the message's own).
    #[allow(clippy::too_many_arguments)]
    pub async fn edited_in_thread(
        &self,
        room: &RoomId,
        target: &str,
        thread: Option<&str>,
        sender: &UserId,
        sender_name: &str,
        body: &str,
        sent_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) {
        if !self.minutes.from_chat {
            return;
        }
        let keys: Vec<&str> = self
            .plenums_in(room)
            .iter()
            .map(|p| p.key.as_str())
            .collect();
        let text = minutes::without_command(body, &keys).to_owned();
        let mut st = self.state.lock().await;
        for base in self.plenums_in(room) {
            let p = self.effective(&st, base);
            let Some((key, i)) = self.find_taken(&st, &p, target) else {
                continue;
            };
            let f = filing(&mut st, &p, &key);
            let t = &mut f.messages[i];
            if t.sender != sender.as_str() {
                info!(plenum = %p.key, event = %target, "An edit by another account: left alone");
                return;
            }
            if sent_at <= t.text_at {
                return; // an older version than the one kept
            }
            t.text_at = sent_at;
            if t.text == text {
                self.save_or_log(&st).await;
                return;
            }
            t.text = text;
            f.pending = true;
            f.changed_at = Some(now);
            if (f.adopted || f.away || f.has_own_copy()) && !f.adopted_told.done {
                f.adopted_due = true;
            }
            if let Err(e) = self.save(&st).await {
                error!("{e:#}");
                return;
            }
            info!(plenum = %p.key, filing = %key, "Chat minutes edited");
            if let Err(e) = self.file(&mut st, &p, &key, now).await {
                warn!(plenum = %p.key, filing = %key, "Filing chat minutes (again at the next tick): {e:#}");
            }
            return;
        }
        drop(st);
        let m = ChatMessage {
            event: target.to_owned(),
            thread: thread.unwrap_or(target).to_owned(),
            sender: sender.to_owned(),
            sender_name: sender_name.to_owned(),
            body: text,
            sent_at,
        };
        self.message(room, m, now).await;
    }

    /// Whether message `target` in `room` is taken as minutes (its sender kept with it).
    pub async fn is_taken(&self, room: &RoomId, target: &str) -> bool {
        let st = self.state.lock().await;
        (self.plenums_in(room).into_iter()).any(|base| {
            self.find_taken(&st, &self.effective(&st, base), target)
                .is_some()
        })
    }

    /// A message deleted in the room: withdrawn when it was minutes.
    pub async fn redacted(&self, room: &RoomId, target: &str, now: DateTime<Utc>) {
        let mut st = self.state.lock().await;
        for base in self.plenums_in(room) {
            let p = self.effective(&st, base);
            let Some((key, i)) = self.find_taken(&st, &p, target) else {
                continue;
            };
            let f = filing(&mut st, &p, &key);
            if f.messages[i].withdrawn.is_some() {
                return;
            }
            f.messages[i].withdrawn = Some(Withdrawn::Deleted);
            f.pending = true;
            f.changed_at = Some(now);
            if let Err(e) = self.save(&st).await {
                error!("{e:#}");
                return;
            }
            info!(plenum = %p.key, filing = %key, "Chat minutes deleted in the room: withdrawn");
            if let Err(e) = self.file(&mut st, &p, &key, now).await {
                warn!(plenum = %p.key, filing = %key, "Filing chat minutes (again at the next tick): {e:#}");
            }
            return;
        }
    }

    /// `(filing, index)` of the message `event` among the plenum's filings.
    fn find_taken(&self, st: &State, p: &Plenum, event: &str) -> Option<(String, usize)> {
        let pm = st.minutes.plenums.get(&p.key)?;
        pm.filings.iter().find_map(|(key, f)| {
            (f.messages.iter())
                .position(|t| t.event == event && t.withdrawn != Some(Withdrawn::Moved))
                .map(|i| (key.clone(), i))
        })
    }

    /// Where minutes go (CHAT-MINUTES.md §4): `(filing key, its day)`. `when`: the day someone gave
    /// (`!minutes <day>`); else the day in the message, else the latest meeting that began.
    fn place(
        &self,
        st: &State,
        p: &Plenum,
        body: &str,
        sent_at: DateTime<Utc>,
        when: Option<When>,
        now: DateTime<Utc>,
    ) -> Result<(String, NaiveDate), String> {
        let today = self.today(now);
        let local_now = now.with_timezone(&self.tz).naive_local();
        let meetings: Vec<(String, MeetingKey)> = st
            .plenums
            .get(&p.key)
            .map(|ps| {
                (ps.meetings.iter())
                    .filter(|(_, m)| m.created && !m.cancelled && !m.skipped)
                    .filter_map(|(id, m)| Some((id.clone(), m.start?)))
                    .collect()
            })
            .unwrap_or_default();
        let (day, meetings) = match when {
            Some(w) => {
                let on: Vec<(String, MeetingKey)> = meetings
                    .into_iter()
                    .filter(|(_, s)| w.matches(*s))
                    .collect();
                let latest = on
                    .iter()
                    .map(|(_, s)| s.date())
                    .filter(|d| *d <= today)
                    .max();
                let day = match (w.year, latest) {
                    (None, Some(d)) => Some(d),
                    _ => when_day(w, today),
                };
                let Some(day) = day else {
                    return Err(format!(
                        "{} is still to come: minutes are filed for a day that has been.",
                        w.describe()
                    ));
                };
                (Some(day), on)
            }
            None => (minutes::day_in(body, today), meetings),
        };
        match minutes::meeting_for(day, &meetings, local_now) {
            Some(id) => {
                let start = meetings
                    .iter()
                    .find(|(m, _)| *m == id)
                    .map(|(_, s)| s.date())
                    .expect("one of them");
                Ok((id, start))
            }
            None => {
                let day = day.unwrap_or_else(|| self.today(sent_at));
                Ok((day_key(day), day))
            }
        }
    }

    /// The message taken as minutes (saved before anything else happens), then filed. Err:
    /// why it is not taken (for the room).
    async fn take(
        &self,
        st: &mut State,
        p: &Plenum,
        m: ChatMessage,
        by: Option<&Sender>,
        when: Option<When>,
        now: DateTime<Utc>,
    ) -> Result<String, String> {
        let (key, day) = self.place(st, p, &m.body, m.sent_at, when, now)?;
        if let Some(why) = self.over_the_limit(st, p, now) {
            return Err(why);
        }
        let pm = st.minutes.plenums.entry(p.key.clone()).or_default();
        let print = former::fingerprint(&m.body);
        if let Some(f) = pm.filings.get(&key) {
            if f.active().any(|t| former::fingerprint(&t.text) == print) {
                return Err(
                    "📥 This text is filed already (an earlier message has it): nothing new."
                        .to_owned(),
                );
            }
        }
        let f = pm
            .filings
            .entry(key.clone())
            .or_insert_with(|| Filing::new(day));
        f.messages.push(Taken {
            event: m.event.clone(),
            thread: m.thread.clone(),
            sender: m.sender.to_string(),
            sender_name: m.sender_name.clone(),
            taken_by: by.map(|s| s.id.to_string()),
            posted_at: m.sent_at,
            text: m.body.clone(),
            text_at: m.sent_at,
            withdrawn: None,
            reaction: Default::default(),
            reaction_event: None,
            receipt: Default::default(),
            receipt_message: None,
        });
        f.pending = true;
        f.changed_at = Some(now);
        // minutes that are the page's own text (or a document of their own from before) do
        // not take this message: its thread hears it
        if (f.adopted || f.away || f.has_own_copy()) && !f.adopted_told.done {
            f.adopted_due = true;
        }
        pm.taken.push(now);
        if let Err(e) = self.save(st).await {
            error!("{e:#}");
            // not saved, not taken: the next delivery or command tries again
            let pm = st.minutes.plenums.get_mut(&p.key).expect("above");
            pm.taken.pop();
            if let Some(f) = pm.filings.get_mut(&key) {
                f.messages.retain(|t| t.event != m.event);
            }
            return Err("⚠️ That could not be saved just now. Please try again.".to_owned());
        }
        info!(plenum = %p.key, filing = %key, event = %m.event, "Minutes from the chat taken");
        if let Err(e) = self.file(st, p, &key, now).await {
            warn!(plenum = %p.key, filing = %key, "Filing chat minutes (again at the next tick): {e:#}");
        }
        Ok(key)
    }

    /// Why no more minutes are taken or moved today ([`TAKES_A_DAY`]), if so.
    fn over_the_limit(&self, st: &State, p: &Plenum, now: DateTime<Utc>) -> Option<String> {
        let today = self.today(now);
        let taken_today = (st.minutes.plenums.get(&p.key))
            .map(|pm| {
                (pm.taken.iter())
                    .filter(|at| at.with_timezone(&self.tz).date_naive() == today)
                    .count()
            })
            .unwrap_or_default();
        (taken_today >= TAKES_A_DAY).then(|| {
            warn!(plenum = %p.key, "Ten minutes taken today: no more until tomorrow");
            format!(
                "⏳ {TAKES_A_DAY} messages were filed as minutes of {} today: no more until \
                 tomorrow.",
                p.name
            )
        })
    }

    /// Who may withdraw or move filed minutes: who posted them, who filed them, the
    /// organizers and the admins.
    fn may_withdraw(&self, p: &Plenum, t: &Taken, sender: &Sender) -> bool {
        let me = sender.id.as_str();
        t.sender == me
            || t.taken_by.as_deref() == Some(me)
            || p.organizers.contains(&sender.id)
            || self.admins.contains(&sender.id)
    }

    /// Every filing with something left to do (at every tick). The first error is the
    /// report's.
    pub(super) async fn file_pending(
        &self,
        st: &mut State,
        p: &Plenum,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let keys: Vec<String> = st
            .minutes
            .plenums
            .get(&p.key)
            .map(|pm| {
                (pm.filings.iter())
                    .filter(|(_, f)| f.pending)
                    .map(|(k, _)| k.clone())
                    .collect()
            })
            .unwrap_or_default();
        let mut first = None;
        for key in keys {
            if let Err(e) = self.file(st, p, &key, now).await {
                warn!(plenum = %p.key, filing = %key, "Filing chat minutes (again at the next tick): {e:#}");
                first.get_or_insert(e);
            }
        }
        self.sync_pin(st, p).await;
        first.map_or(Ok(()), Err)
    }

    /// The plenum's latest minutes in the room, from either door: the newest filing's latest
    /// message, or the bot's minutes message of a later meeting.
    fn latest_minutes(&self, st: &State, p: &Plenum) -> Option<String> {
        let pm = st.minutes.plenums.get(&p.key)?;
        let chat = (pm.filings.values())
            .filter(|f| f.has_active())
            .max_by_key(|f| f.day)
            .and_then(|f| {
                let t = f.active().max_by_key(|t| t.posted_at)?;
                Some((f.day, t.event.clone()))
            });
        let wiki = pm.wiki_message.as_ref().map(|w| (w.day, w.event.clone()));
        match (chat, wiki) {
            (Some(c), Some(w)) => Some(if w.0 > c.0 { w.1 } else { c.1 }),
            (c, w) => c.or(w).map(|(_, e)| e),
        }
    }

    /// The latest minutes pinned in the room (CHAT-MINUTES.md §6), the bot's previous pin taken out; never
    /// anyone else's. Only when that changes; a room that does not let the bot is logged once.
    pub(super) async fn sync_pin(&self, st: &mut State, p: &Plenum) {
        if !self.minutes.from_chat || !self.minutes.pin {
            return;
        }
        let wanted = self.latest_minutes(st, p);
        let pm = st.minutes.plenums.entry(p.key.clone()).or_default();
        if wanted == pm.pinned || (wanted.is_some() && wanted == pm.pin_refused) {
            return;
        }
        let unpin: Vec<String> = pm.pinned.iter().cloned().collect();
        match self.chat.set_pins(&p.room, wanted.as_deref(), &unpin).await {
            Ok(true) => {
                info!(plenum = %p.key, "The latest minutes are pinned in the room");
                pm.pinned = wanted;
                pm.pin_refused = None;
            }
            Ok(false) => {
                warn!(plenum = %p.key, "The room does not let the bot pin (it needs the power level for m.room.pinned_events): the minutes stay unpinned");
                pm.pin_refused = wanted;
            }
            Err(e) => {
                warn!(plenum = %p.key, "Pinning the latest minutes (again at the next tick): {e:#}");
                return;
            }
        }
        self.save_or_log(st).await;
    }

    /// The filing's copy written, its messages answered, what they say read and applied.
    async fn file(&self, st: &mut State, p: &Plenum, key: &str, now: DateTime<Utc>) -> Result<()> {
        // read first: a close while the wiki or the room fails has what they say
        // (a section changed in the wiki is read instead: `sync_section`; one that is the
        // page's own text is followed no more)
        let f = filing(st, p, key);
        if !f.adopted && !(f.ahead && f.created) {
            f.read = messages_read(f);
        }
        // 📥 at once: a wiki that is down holds up no sign of life (tried again below)
        if let Err(e) = self.react(st, p, key).await {
            warn!(plenum = %p.key, filing = %key, "Reacting to chat minutes (again at the next tick): {e:#}");
        }
        self.sync_section(st, p, key, now).await?;
        self.answer_messages(st, p, key).await?;
        // a meeting closed already, or none: applied now (else its close does it)
        let open = (st.plenums.get(&p.key))
            .and_then(|ps| ps.meetings.get(key))
            .is_some_and(|m| !m.close.done && !m.cancelled && !m.skipped);
        if !open {
            self.apply(st, p, key, now).await?;
            self.refresh_box(st, p, key).await?;
        }
        if filing(st, p, key).has_active() {
            self.shorten_template(st, p, key, true).await?;
        }
        filing(st, p, key).pending = false;
        self.save(st).await
    }

    /// The chat template for meeting `key` (or the next one): the plenum's document, its open
    /// page's topics and the open tasks for a meeting shared in full (CHAT-MINUTES.md §9).
    async fn template_for(&self, st: &State, p: &Plenum, key: &str) -> Result<String> {
        let ps = &st.plenums[&p.key];
        let m = ps.meetings.get(key).context("no such meeting")?;
        let start = m.start.context("a meeting without a start")?;
        let template = match &ps.chat_template_doc_id {
            Some(id) => match self.wiki.doc(id).await? {
                Some(d) => protocol::chat_template_of(&d.text),
                None => protocol::DEFAULT_CHAT_TEMPLATE.to_owned(),
            },
            None => protocol::DEFAULT_CHAT_TEMPLATE.to_owned(),
        };
        let (mut topics, mut tasks) = (Vec::new(), Vec::new());
        if publication(p, m) == Publication::Full {
            if m.created {
                if let Some(page_doc) = self.wiki.doc(&m.doc_id).await? {
                    topics = page::topics(&page_doc.text)
                        .iter()
                        .map(|t| minutes::literal(&protocol::plain_mentions(&t.title())))
                        .collect();
                }
            }
            // the wiki's mentions as names: the room is no wiki page
            tasks = (ps.open_tasks.iter())
                .filter(|t| protocol::may_share_task(&t.text, &ps.withheld_tasks))
                .map(|t| protocol::plain_mentions(&t.text))
                .collect();
        }
        Ok(protocol::render_chat_template(
            &template, p, start, &topics, &tasks,
        ))
    }

    /// The template by itself after the reminder, once per meeting (`messages all` only; left
    /// out counts as done).
    pub(super) async fn post_template(&self, st: &mut State, p: &Plenum, key: &str) -> Result<()> {
        let m = meeting(st, p, key);
        if m.template.done {
            return Ok(());
        }
        if !sends(p.messages, Notice::Template) {
            m.template.done = true;
            return self.save(st).await;
        }
        let txn = m.template.txn();
        self.save(st).await?;
        let text = self.template_for(st, p, key).await?;
        let event = self
            .chat
            .post(&p.room, &text, Notice::Template, &txn)
            .await?;
        let m = meeting(st, p, key);
        m.template_message = Some(LinkMessage {
            event,
            text,
            edits: 0,
        });
        m.template.done = true;
        info!(plenum = %p.key, meeting = %key, "Chat template posted");
        self.save(st).await
    }

    /// The meeting's automatic template message edited down to one line, once: when its
    /// minutes are filed, or when it closes without any (never deleted: a deletion leaves a
    /// placeholder, and an edit pings nobody).
    pub(super) async fn shorten_template(
        &self,
        st: &mut State,
        p: &Plenum,
        key: &str,
        filed: bool,
    ) -> Result<()> {
        let Some(m) = st
            .plenums
            .get_mut(&p.key)
            .and_then(|ps| ps.meetings.get_mut(key))
        else {
            return Ok(());
        };
        let when = m.start.map(schedule::describe_meeting).unwrap_or_default();
        let Some(sent) = m.template_message.as_mut() else {
            return Ok(());
        };
        let text = if filed {
            format!(
                "{TEMPLATE_SHORT} {} on {when}. The minutes are filed.",
                p.name
            )
        } else {
            format!(
                "{TEMPLATE_SHORT} {} on {when}. The meeting is closed. `!minutes template` \
                 gives it again.",
                p.name
            )
        };
        // once: shortened already (either way), it stays as it is
        if sent.edits > 0 && sent.text.starts_with(TEMPLATE_SHORT) {
            return Ok(());
        }
        // the same transaction for a try that failed: the homeserver drops a second one
        sent.edits = 1;
        let (event, txn) = (sent.event.clone(), format!("plenum-edit-{}-1", sent.event));
        self.save(st).await?;
        self.chat.edit(&p.room, &event, &text, &txn).await?;
        if let Some(sent) = meeting(st, p, key).template_message.as_mut() {
            sent.text = text;
        }
        self.save(st).await
    }

    /// `!minutes template`: one line, then the template by itself (a message nothing is
    /// before or after, so a phone copies exactly it). For the meeting that is on, else the
    /// next. Answers, not edited later.
    pub(super) async fn template_command(
        &self,
        st: &mut State,
        p: &Plenum,
        now: DateTime<Utc>,
    ) -> String {
        if !self.minutes.from_chat {
            return OFF.to_owned();
        }
        let key = match self.current_meeting(st, p, now) {
            Some(k) => Some(k),
            None => self.next_meeting(st, p, now).map(|(k, _)| k),
        };
        let Some(key) = key else {
            return format!("{} has no meeting in the calendar.", p.name);
        };
        if !st.plenums[&p.key].meetings.contains_key(&key) {
            // a date of the calendar not prepared yet: its start from the calendar
            let ps = st.plenums.get_mut(&p.key).expect("next_meeting made it");
            if let Some(o) = ps.occurrences.iter().find(|o| o.id == key).cloned() {
                ps.meetings.insert(
                    key.clone(),
                    Meeting {
                        doc_id: uuid::Uuid::new_v4().to_string(),
                        start: Some(o.start),
                        end: o.end,
                        ..Default::default()
                    },
                );
            }
        }
        let text = match self.template_for(st, p, &key).await {
            Ok(t) => t,
            Err(e) => {
                warn!(plenum = %p.key, "The chat template: {e:#}");
                return "⚠️ The wiki does not answer just now. Please try again in a moment."
                    .to_owned();
            }
        };
        let when = (st.plenums[&p.key].meetings[&key].start)
            .map(schedule::describe_meeting)
            .unwrap_or_default();
        let line = format!(
            "📋 The template for {} on {when}: copy the next message, fill it in, post it. Below \
             each topic a line each: {}.",
            p.name,
            protocol::MARKERS_HELP
        );
        let id = uuid::Uuid::new_v4();
        let sent = async {
            (self.chat)
                .send(&p.room, &line, Notice::Template, &format!("plenum-tl-{id}"))
                .await?;
            (self.chat)
                .post(&p.room, &text, Notice::Template, &format!("plenum-tt-{id}"))
                .await
        };
        match sent.await {
            Ok(_) => String::new(),
            Err(e) => {
                warn!(plenum = %p.key, "Posting the chat template: {e:#}");
                "⚠️ The template could not be posted just now. Please try again.".to_owned()
            }
        }
    }

    /// The meeting's chat minutes, once copied (or adopted): a filing with a message left.
    pub(super) fn chat_minutes_of(&self, st: &State, p: &Plenum, key: &str) -> Option<Filing> {
        if !self.minutes.from_chat {
            return None;
        }
        (st.minutes.plenums.get(&p.key))
            .and_then(|pm| pm.filings.get(key))
            .filter(|f| f.has_active() && (f.created || f.adopted))
            .cloned()
    }

    /// The page's outcome with the chat minutes' (CHAT-MINUTES.md §1: the union): their decisions and tasks
    /// added, the tasks a done line closes taken out, and those closed for this page before
    /// (`done_for_open_pages`, the meeting at `start`) too. The tasks closed now.
    pub(super) fn merge_chat(
        &self,
        st: &State,
        p: &Plenum,
        outcome: &mut protocol::Outcome,
        chat: Option<&Filing>,
        start: MeetingKey,
    ) -> Vec<String> {
        let mut closed = Vec::new();
        if let Some(f) = chat {
            for d in &f.read.decisions {
                if !outcome.decisions.contains(d) {
                    outcome.decisions.push(d.clone());
                }
            }
            for t in &f.read.tasks {
                if !outcome.tasks.contains(t) {
                    outcome.tasks.push(t.clone());
                }
            }
            let (done, open): (Vec<String>, Vec<String>) = std::mem::take(&mut outcome.tasks)
                .into_iter()
                .partition(|t| f.read.done.iter().any(|d| minutes::closes(d, t)));
            outcome.tasks = open;
            closed = done;
        }
        if let Some(ps) = st.plenums.get(&p.key) {
            (outcome.tasks).retain(|t| {
                !(ps.done_for_open_pages.iter())
                    .any(|d| start <= d.until && minutes::same_task(&d.text, t))
            });
        }
        closed
    }

    /// The latest start among the open pages (made, not closed) but `except`'s: a task closed
    /// now is closed for them. None: no such page.
    pub(super) fn latest_open_page(
        &self,
        st: &State,
        p: &Plenum,
        except: Option<&str>,
    ) -> Option<MeetingKey> {
        (st.plenums.get(&p.key)?.meetings.iter())
            .filter(|(id, _)| Some(id.as_str()) != except)
            .filter(|(_, m)| m.created && !m.close.done && !m.cancelled && !m.skipped)
            .filter_map(|(_, m)| m.start)
            .max()
    }

    /// The postponed lines of chat minutes that name no topic of the page: topics of their own
    /// for the next page (once: one already waiting is not added again).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn keep_postponed(
        &self,
        st: &mut State,
        p: &Plenum,
        postponed: &[String],
        topics: &[page::Topic],
        from: MeetingKey,
        link: &str,
        shared: Publication,
    ) {
        let ps = st.plenums.entry(p.key.clone()).or_default();
        for line in postponed {
            if topics
                .iter()
                .any(|t| page::postponed_names(std::slice::from_ref(line), t))
            {
                continue;
            }
            let block = page::postponed_block(line, from.date(), link);
            let heading = page::block_heading(&block).to_owned();
            if ps.open_topics.iter().any(|t| t.heading == heading) {
                continue;
            }
            ps.open_topics.push(CarriedTopic {
                heading,
                block,
                from,
                publication: shared,
                written_to: None,
            });
        }
    }

    /// The close of a meeting with chat minutes is done: what of them it applied (their
    /// section is on the page already).
    pub(super) async fn closed_with_chat(
        &self,
        st: &mut State,
        p: &Plenum,
        key: &str,
        f: &Filing,
        link: &str,
    ) -> Result<()> {
        let fm = filing(st, p, key);
        fm.applied = Some(f.read.clone());
        fm.listed = Some(f.read.decisions.clone());
        fm.applied_link = Some(link.to_owned());
        fm.noted_on_page = true;
        self.save(st).await
    }

    /// Past its closing time, a meeting whose page has no result and no decision waits for
    /// chat minutes (CHAT-MINUTES.md §7), at most `wait_days` after its end; the page is read at most every
    /// [`WAIT_CHECK_EVERY`].
    pub(super) async fn waits_for_minutes(
        &self,
        st: &mut State,
        p: &Plenum,
        key: &str,
        end: DateTime<Utc>,
        close_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        if !self.minutes.from_chat || self.minutes.wait_days == 0 {
            return Ok(false);
        }
        let until = close_at.max(end + Duration::days(i64::from(self.minutes.wait_days)));
        if now >= until {
            return Ok(false);
        }
        let m = meeting(st, p, key);
        if m.close
            .wait_checked
            .is_some_and(|at| now - at < WAIT_CHECK_EVERY)
        {
            return Ok(true);
        }
        let doc_id = m.doc_id.clone();
        let Some(doc) = self.wiki.doc(&doc_id).await? else {
            return Ok(false); // the close says the page is gone
        };
        let written = !protocol::extract(&doc.text).decisions.is_empty()
            || page::topics(&doc.text).iter().any(|t| !t.reading.carried());
        if written {
            return Ok(false);
        }
        if m.close.wait_checked.is_none() {
            info!(plenum = %p.key, meeting = %key, "No result on the page: waiting for minutes from the chat");
        }
        meeting(st, p, key).close.wait_checked = Some(now);
        self.save(st).await?;
        Ok(true)
    }

    /// Once, `nudge_days` after the end of a meeting that waits for its minutes: the room
    /// hears that none came (`messages all` only; left out counts as done).
    pub(super) async fn nudge(
        &self,
        st: &mut State,
        p: &Plenum,
        key: &str,
        end: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let days = self.minutes.nudge_days;
        let m = meeting(st, p, key);
        if days == 0 || m.close.nudge.done || now < end + Duration::days(i64::from(days)) {
            return Ok(());
        }
        if !sends(p.messages, Notice::MinutesMissing) {
            m.close.nudge.done = true;
            return self.save(st).await;
        }
        let txn = m.close.nudge.txn();
        let start = m.start.context("a meeting without a start")?;
        let link = (publication(p, m) != Publication::Confidential).then(|| self.link_of(m));
        self.save(st).await?;
        let text = minutes::nudge(&p.name, start, link.as_deref());
        self.chat
            .send(&p.room, &text, Notice::MinutesMissing, &txn)
            .await?;
        meeting(st, p, key).close.nudge.done = true;
        info!(plenum = %p.key, meeting = %key, "No minutes yet: the room was reminded");
        self.save(st).await
    }

    /// The plenum's lists follow minutes that say something else now than when they were last
    /// applied (`old`, `new`): decisions replace theirs, tasks join or leave the open ones,
    /// done lines (and `resolved`: tasks that are not open in the minutes any more) close
    /// them, new postponed topics wait for the next page. Applied twice, it changes nothing
    /// more.
    pub(super) async fn lists_follow(
        &self,
        st: &mut State,
        p: &Plenum,
        old: &Read,
        new: &Read,
        resolved: &[String],
        at: &Place<'_>,
    ) -> Result<()> {
        let (day, from, link, shared) = (at.day, at.from, at.link, at.shared);
        let open_until = self.latest_open_page(st, p, None);
        let ps = st.plenums.entry(p.key.clone()).or_default();
        let carried = |text: &String| Carried {
            text: text.clone(),
            date: day,
            link: link.to_owned(),
        };
        // the overview's latest decisions (the new ones taken out first: a second run after a
        // step failed adds none twice)
        (ps.decisions).retain(|d| {
            !(d.link == link
                && (old.decisions.contains(&d.text) || new.decisions.contains(&d.text)))
        });
        ps.decisions.extend(new.decisions.iter().map(carried));
        ps.decisions.sort_by_key(|d| d.date);
        // the open tasks
        (ps.open_tasks).retain(|t| !(old.tasks.contains(&t.text) && !new.tasks.contains(&t.text)));
        // only those new in the minutes: one closed since (on a later page) stays closed
        for t in new.tasks.iter().filter(|t| !old.tasks.contains(t)) {
            if !ps.open_tasks.iter().any(|o| &o.text == t) {
                ps.open_tasks.push(carried(t));
            }
            if shared != Publication::Full && !ps.withheld_tasks.contains(t) {
                ps.withheld_tasks.push(t.clone());
            }
        }
        // (a resolved task also as a later page carried it on, "(since …)": that page's close
        // set the open tasks anew)
        let mut closed: Vec<String> = (ps.open_tasks.iter())
            .filter(|t| {
                new.done.iter().any(|d| minutes::closes(d, &t.text))
                    || resolved.iter().any(|r| minutes::same_task(r, &t.text))
            })
            .map(|t| t.text.clone())
            .collect();
        ps.open_tasks.retain(|t| !closed.contains(&t.text));
        closed.extend(resolved.iter().cloned());
        if let Some(until) = open_until {
            remember_done(ps, closed, until);
        }
        // new postponed topics
        let fresh: Vec<String> = (new.postponed.iter())
            .filter(|l| !old.postponed.contains(l))
            .cloned()
            .collect();
        self.keep_postponed(st, p, &fresh, &[], from, link, shared);
        // the new tasks onto the next page when it is open already: its close reads the open
        // tasks from it, and would drop what it never had (before what was applied is saved,
        // so a wiki that fails here is tried again)
        let added: Vec<Carried> = (st.plenums[&p.key].open_tasks.iter())
            .filter(|t| new.tasks.contains(&t.text) && !old.tasks.contains(&t.text))
            .cloned()
            .collect();
        self.tasks_onto_next_page(st, p, from, &added).await
    }

    /// Chat minutes of a meeting closed already, or of none (CHAT-MINUTES.md §7 "After the
    /// close"): the plenum's lists follow what they say now. Decisions replace theirs (a block
    /// in the decision list when they changed, "updated" after the first), tasks join or leave
    /// the open ones and done lines close them, new postponed topics wait for the next page; a
    /// closed page's result box is written anew (`refresh_box`).
    async fn apply(&self, st: &mut State, p: &Plenum, key: &str, now: DateTime<Utc>) -> Result<()> {
        let f = filing(st, p, key).clone();
        let new = if f.has_active() {
            f.read.clone()
        } else {
            Read::default()
        };
        let m = (st.plenums.get(&p.key))
            .and_then(|ps| ps.meetings.get(key))
            .filter(|m| m.created && m.close.done)
            .cloned();
        let page_link = f.url.as_deref().map(|u| self.wiki.link(u));
        let link = match (&f.applied_link, &m, &page_link) {
            (Some(l), ..) => l.clone(),
            (None, Some(m), _) => self.link_of(m),
            (None, None, Some(l)) => l.clone(),
            // nothing was applied and there is no page (withdrawn before it was written)
            (None, None, None) => return Ok(()),
        };
        let old = f.applied.clone().unwrap_or_default();
        let shared = m.as_ref().map_or(p.publication, |m| publication(p, m));
        let day = f.day;
        // a block begun before (a failure, or a restart, after it was saved): when it is in
        // the list, its decisions are listed
        let mut f = f;
        if let Some((heading, listed)) = f.listing.clone() {
            let (_, _, decisions) = self.setup(st, p).await?;
            let fm = filing(st, p, key);
            if decisions.text.contains(&heading[4..]) {
                fm.listed = Some(listed);
            }
            fm.listing = None;
            f = fm.clone();
            self.save(st).await?;
        }
        // the decision list: a block when the decisions changed
        let listed_now = f.listed.clone().unwrap_or_default();
        if new.decisions != listed_now {
            let (_, _, decisions) = self.setup(st, p).await?;
            let title = (f.title.clone()).unwrap_or_else(|| format!("{} {}", p.name, day));
            let first = f.listed.is_none();
            // with the time: two changes on one day are two blocks
            let at = format!(
                "{}, {}",
                schedule::describe_day(self.today(now)),
                now.with_timezone(&self.tz).format("%H:%M")
            );
            let plain = format!("### [{}]({link})", minutes::literal(&title));
            let heading = if first && !decisions.text.contains(&plain[4..]) {
                plain
            } else if first {
                // the page has a block of its own already (its close, a change followed
                // since): the chat minutes' first one is told apart from it, or it would be
                // taken for landed and never written
                format!("{plain} (chat minutes {at})")
            } else if !f.has_active() {
                format!(
                    "### [{}]({link}) (withdrawn {at})",
                    minutes::literal(&title)
                )
            } else {
                format!("### [{}]({link}) (updated {at})", minutes::literal(&title))
            };
            let mut block = format!("{heading}\n\n");
            if new.decisions.is_empty() {
                block.push_str("No decisions any more.\n");
            }
            for d in &new.decisions {
                let d = d.replace('[', "\\[").replace(']', "\\]");
                block.push_str(&format!("* {d}\n"));
            }
            // saved before the append: a block that landed before a failure is found again by
            // its heading (above), whatever the time of the next try
            if !decisions.text.contains(&heading[4..]) {
                filing(st, p, key).listing = Some((heading.clone(), new.decisions.clone()));
                self.save(st).await?;
                self.wiki
                    .append(&decisions.id, &format!("\n\n{block}"))
                    .await?;
            }
            let fm = filing(st, p, key);
            fm.listed = Some(new.decisions.clone());
            fm.listing = None;
            self.save(st).await?;
        }
        let from = match &m {
            Some(m) => m.start.context("a meeting without a start")?,
            None => MeetingKey(day.and_time(chrono::NaiveTime::MIN)),
        };
        let place = Place {
            day,
            from,
            link: &link,
            shared,
        };
        self.lists_follow(st, p, &old, &new, &[], &place).await?;
        let fm = filing(st, p, key);
        fm.applied = Some(new);
        fm.applied_link = Some(link);
        // (for an image of before, after a rollback: no link line to a copy on the page)
        fm.noted_on_page = true;
        info!(plenum = %p.key, filing = %key, "Chat minutes applied to the plenum's lists");
        self.save(st).await
    }

    /// `(collection, parent)` for the page of a day without a meeting: below "<Name>: Minutes".
    async fn day_page_place(&self, st: &mut State, p: &Plenum) -> Result<(String, String)> {
        let ready = st
            .plenums
            .get(&p.key)
            .is_some_and(|ps| ps.collection_id.is_some() && ps.protocols_doc_id.is_some());
        if !ready {
            self.setup(st, p).await?;
        }
        let ps = &st.plenums[&p.key];
        let collection = ps.collection_id.clone().context("no collection")?;
        let protocols = ps.protocols_doc_id.clone().context("no minutes document")?;
        Ok((collection, protocols))
    }

    /// The page the minutes are a section of, chosen once and saved before anything is written
    /// (CHAT-MINUTES.md §2): the meeting's page when it is made and still in the wiki, else a
    /// page of their day ("<Name> YYYY-MM-DD", below "<Name>: Minutes"), made here with the
    /// section in it. None: the page chosen before is gone from the wiki.
    async fn section_page(
        &self,
        st: &mut State,
        p: &Plenum,
        key: &str,
        section: (&str, &str),
    ) -> Result<Option<Doc>> {
        let f = filing(st, p, key).clone();
        if let Some(id) = &f.page {
            if f.day_page && !f.created {
                // made before a restart, or to be made now
                if let Some(d) = self.wiki.doc(id).await? {
                    return Ok(Some(d));
                }
                return self.make_day_page(st, p, key, section).await.map(Some);
            }
            return self.wiki.doc(id).await;
        }
        let meeting_page = (st.plenums.get(&p.key))
            .and_then(|ps| ps.meetings.get(key))
            .filter(|m| m.created)
            .map(|m| m.doc_id.clone());
        if let Some(id) = meeting_page {
            // (an archived page takes no write: the minutes get a page of their day)
            if let Some(d) = self.wiki.doc(&id).await?.filter(|d| !d.archived) {
                let fm = filing(st, p, key);
                fm.page = Some(id);
                fm.day_page = false;
                self.save(st).await?;
                return Ok(Some(d));
            }
        }
        let fm = filing(st, p, key);
        fm.page = Some(fm.doc_id.clone());
        fm.day_page = true;
        self.save(st).await?;
        self.make_day_page(st, p, key, section).await.map(Some)
    }

    /// The page of a day's minutes, made with their section in it (`notice`, `body`). The
    /// write is saved first: a page that was made although the answer never came is known by it.
    async fn make_day_page(
        &self,
        st: &mut State,
        p: &Plenum,
        key: &str,
        (notice, body): (&str, &str),
    ) -> Result<Doc> {
        let (collection, parent) = self.day_page_place(st, p).await?;
        let fm = filing(st, p, key);
        fm.writing = Some(crate::state::Writing {
            merged: merge::merge(&[], body, ""),
            notice: notice.to_owned(),
            left_of: Vec::new(),
        });
        let f = fm.clone();
        self.save(st).await?;
        let section = &page::section(notice, body);
        let title = format!("{} {}", p.name, f.day.format("%Y-%m-%d"));
        info!(plenum = %p.key, filing = %key, "Making the page of a day's chat minutes");
        self.wiki
            .create_doc(
                &f.doc_id,
                &collection,
                Some(&parent),
                &title,
                &minutes::day_page_text(&p.name, f.day, section),
            )
            .await
    }

    /// The chat minutes' section brought in line with their messages (CHAT-MINUTES.md §2):
    /// put onto the page once, then each change of a message applied to the section as the
    /// wiki has it now (`merge`: line by line, never over a line a person changed there), and
    /// the bot's lines taken off again when no message is left. The page is read first every
    /// time, so a change people made is seen here too (`ahead`, `skipped`).
    ///
    /// Every write replaces exactly the section as it was just read (Outline's patch by
    /// `findText`): the rest of the page is never touched, and a section someone changes at
    /// the same moment is not found and read anew at the next tick. The write is saved before
    /// it is made (`writing`), so one whose answer was lost is known as the bot's own.
    pub(super) async fn sync_section(
        &self,
        st: &mut State,
        p: &Plenum,
        key: &str,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let f = filing(st, p, key).clone();
        if f.has_own_copy() || f.adopted {
            // a copy of its own from before (left to `!minutes migrate`), or the page's own text
            return Ok(());
        }
        let active: Vec<&Taken> = f.active().collect();
        if active.is_empty() && !f.created && f.writing.is_none() {
            return Ok(());
        }
        let room = p.room.as_str();
        let new = minutes::section_body(&active, self.tz, room, &p.name);
        let first = minutes::section_notice(&active, self.tz, room, false);
        let due = !merge::carried(&f.pairs, &new);
        let Some(doc) = self.section_page(st, p, key, (&first, &new)).await? else {
            if active.is_empty() && (f.day_page || !f.created) {
                // withdrawn, and their day's page is gone (in the trash already, or the bot's
                // removal whose answer was lost), or nothing was ever written: nothing is
                // left to take off
                return self.off_the_page(st, p, key, false, true).await;
            }
            // (also withdrawn: the meeting's page may come back with the section on it,
            // which then comes off)
            info!(plenum = %p.key, filing = %key, "The page of the chat minutes is deleted in the wiki: not made again, looked for at every check");
            return self.away(st, p, key, due, now).await;
        };
        // archived: Outline refuses every write (403), which would fail at every tick
        if doc.archived {
            if active.is_empty() && !f.created {
                return self.off_the_page(st, p, key, false, false).await;
            }
            // (withdrawn too: restored, the section comes off then)
            info!(plenum = %p.key, filing = %key, "The page of the chat minutes is archived: the section is left as it is, looked for at every check");
            return self.away(st, p, key, due, now).await;
        }
        if f.away {
            info!(plenum = %p.key, filing = %key, "The page of the chat minutes is back in the wiki: followed again");
            let fm = filing(st, p, key);
            fm.away = false;
            fm.adopted_due = false;
            fm.adopted_told = Default::default();
            self.save(st).await?;
        }
        let found = page::chat_section(&doc.text);
        let body = found.as_ref().map_or("", |s| &doc.text[s.body.clone()]);
        // the bot's own write whose answer was lost (or the day's page made with the section)
        if let Some(w) = filing(st, p, key).writing.take() {
            if found.is_some() && w.merged.is(body) {
                let fm = filing(st, p, key);
                fm.pairs = w.merged.pairs(body);
                fm.notice = Some(w.notice);
                fm.created = true;
                // (the parts it took out are gone from the pairs: the cut below finds
                // nothing to say about them any more)
                for event in w.left_of {
                    if !fm.left_of.contains(&event) {
                        fm.left_of.push(event);
                    }
                }
            }
            self.save(st).await?;
        }
        let f = filing(st, p, key).clone();
        match (&found, f.created) {
            // withdrawn, and the section is off the page already (a removal whose answer was
            // lost, or people took it away): the withdrawal is done, a message taken again
            // later puts a section on the page again
            (None, true) if active.is_empty() => {
                let left = doc.text.contains(minutes::WITHDRAWN_LINE);
                return self.off_the_page(st, p, key, left, false).await;
            }
            (None, true) => {
                info!(plenum = %p.key, filing = %key, "The chat minutes' section was dissolved in the wiki: its text is the page's own");
                return self.release(st, p, key, due).await;
            }
            (Some(_), false) => {
                info!(plenum = %p.key, filing = %key, "The page has a chat section the bot did not write: nothing is written into it");
                return self.release(st, p, key, true).await;
            }
            _ => {}
        }
        if active.is_empty() {
            let merged = merge::merge(&f.pairs, &new, body);
            return self
                .withdraw_section(st, p, key, &doc, found, &merged)
                .await;
        }
        // one of several messages withdrawn: its part comes out first (its lines people
        // changed or added go under the withdrawn notice), then the merge goes on with the
        // messages that are left
        let gone: Vec<(String, String)> = (f.messages.iter())
            .filter(|t| t.withdrawn.is_some())
            .map(|t| {
                let link = minutes::matrix_link(room, &t.event, &t.sender);
                (link, t.event.clone())
            })
            .collect();
        let links: Vec<String> = gone.iter().map(|(link, _)| link.clone()).collect();
        let cut = (found.as_ref()).and_then(|_| minutes::cut_withdrawn(&f.pairs, body, &links));
        let merged = match &cut {
            Some(c) => merge::merge(&c.pairs, &new, &c.body),
            None => merge::merge(&f.pairs, &new, body),
        };
        let notice = minutes::section_notice(&active, self.tz, room, merged.ahead);
        let mut body_now = body.to_owned();
        let mut page_now = doc.clone();
        if found.is_none()
            || merged.changed
            || cut.is_some()
            || f.notice.as_deref() != Some(notice.as_str())
        {
            let mut want = page::section(&notice, &merged.text);
            if let Some(c) = cut.as_ref().filter(|c| !c.moved.is_empty()) {
                want.push_str("\n\n");
                want.push_str(&page::section(minutes::WITHDRAWN_NOTICE, &c.moved));
            }
            let left_of = (gone.iter())
                .filter(|(link, _)| cut.as_ref().is_some_and(|c| c.left_of.contains(link)))
                .map(|(_, event)| event.clone())
                .collect();
            filing(st, p, key).writing = Some(crate::state::Writing {
                merged: merged.clone(),
                notice: notice.clone(),
                left_of,
            });
            self.save(st).await?;
            let applied = match &found {
                Some(s) => {
                    self.wiki
                        .patch(&doc.id, &doc.text[s.range.clone()], &want)
                        .await?
                }
                None => {
                    self.insert_section(&doc, &want).await?;
                    true
                }
            };
            if !applied {
                // read a moment ago: someone is changing it right now (read anew at the next
                // tick), or Outline does not find the text it gave; after a few tries the
                // change waits for the next check of the section, and the thread says so
                let fm = filing(st, p, key);
                fm.writing = None;
                fm.misses += 1;
                if fm.misses < crate::state::SECTION_MISSES {
                    self.save(st).await?;
                    anyhow::bail!(
                        "the chat minutes' section changed while it was written (tried again)"
                    );
                }
                warn!(plenum = %p.key, filing = %key, "The chat minutes' section could not be written; tried again at its next check");
                fm.misses = 0;
                fm.unwritten = true;
                fm.checked_at = Some(now);
                return self.save(st).await;
            }
            let back = (self.wiki.doc(&doc.id).await?)
                .context("the page vanished while it was written")?;
            let Some(s) = page::chat_section(&back.text) else {
                warn!(plenum = %p.key, filing = %key, "The chat minutes' section is not on the page after the write");
                return self.release(st, p, key, true).await;
            };
            body_now = back.text[s.body].to_owned();
            page_now = back;
            info!(plenum = %p.key, filing = %key, skipped = merged.skipped.len(), "The chat minutes' section follows its messages");
        }
        let fm = filing(st, p, key);
        fm.pairs = merged.pairs(&body_now);
        fm.writing = None;
        fm.created = true;
        fm.notice = Some(notice);
        fm.ahead = merged.ahead;
        fm.left = false;
        for (link, event) in &gone {
            let left = cut.as_ref().is_some_and(|c| c.left_of.contains(link));
            if left && !fm.left_of.contains(event) {
                fm.left_of.push(event.clone());
            }
        }
        // (kept until the thread has heard them: `answer_messages`)
        fm.skipped.extend(merged.skipped.iter().cloned());
        fm.unwritten = false;
        fm.seen = Some(minutes::exact(&body_now));
        fm.checked_at = Some(now);
        fm.misses = 0;
        fm.url = Some(page_now.url.clone());
        fm.title = Some(page_now.title.clone());
        // the page ahead of the messages: the plenum's lists follow the page
        let read = match merged.ahead {
            true => self.section_reading(p, fm, &body_now).0,
            false => messages_read(fm),
        };
        fm.read = read;
        self.save(st).await
    }

    /// What the chat minutes say with the changes people made to their section in the wiki
    /// (`minutes::with_wiki_changes`), for the plenum's lists and as a document. When the
    /// section cannot be laid against the messages (an edit of a message not carried over
    /// yet), it is read by itself.
    pub(super) fn section_reading(
        &self,
        p: &Plenum,
        f: &Filing,
        section: &str,
    ) -> (Read, crate::record::Record) {
        let active: Vec<&Taken> = f.active().collect();
        let room = p.room.as_str();
        match minutes::with_wiki_changes(&active, self.tz, room, &p.name, &f.pairs, section) {
            Some(texts) => (
                (texts.iter())
                    .map(|t| minutes::read(t))
                    .fold(Read::default(), |all, r| all.union(&r)),
                minutes::record(&texts.join("\n\n")),
            ),
            None => {
                let r = crate::record::parse(section, crate::record::Source::Wiki);
                (r.to_read(), r)
            }
        }
    }

    /// No message is left: the bot's own lines come off the page (a page made for the day that
    /// has nothing else goes to the wiki's trash, Outline keeps it 30 days). The lines people
    /// changed or added in the section stay, under a notice that says so (never read as
    /// minutes); what the sender took back in Matrix is not kept in the wiki, and the thread
    /// says what stayed. (The same as when one of several messages is withdrawn.)
    async fn withdraw_section(
        &self,
        st: &mut State,
        p: &Plenum,
        key: &str,
        doc: &Doc,
        found: Option<page::Section>,
        merged: &merge::Merged,
    ) -> Result<()> {
        let f = filing(st, p, key).clone();
        let (mut page_gone, mut left) = (false, false);
        if let Some(s) = found {
            let section = &doc.text[s.range.clone()];
            let gone = "the chat minutes' section changed while it was taken off (tried again)";
            // (an empty paragraph Outline wrote, `\`, is nobody's text)
            let theirs = (merged.text.lines())
                .any(|l| l.chars().any(|c| c.is_alphanumeric() || !c.is_ascii()));
            if theirs {
                let rest = page::section(minutes::WITHDRAWN_NOTICE, &merged.text);
                if !self.wiki.patch(&doc.id, section, &rest).await? {
                    anyhow::bail!(gone);
                }
                left = true;
                info!(plenum = %p.key, filing = %key, "Chat minutes withdrawn: the lines people changed or added in the wiki stay on the page");
            } else if f.day_page
                && former::fingerprint(&doc.text)
                    == former::fingerprint(&minutes::day_page_text(&p.name, f.day, section))
            {
                self.wiki.delete(&doc.id).await?;
                page_gone = true;
                info!(plenum = %p.key, filing = %key, "Chat minutes withdrawn: their day's page is in the wiki's trash");
            } else if !self.wiki.patch(&doc.id, section, "").await? {
                anyhow::bail!(gone);
            } else {
                info!(plenum = %p.key, filing = %key, "Chat minutes withdrawn: their section is off the page");
            }
        }
        self.off_the_page(st, p, key, left, page_gone).await
    }

    /// The withdrawn minutes' section is off the page (`left`: it stayed as the page's own
    /// text; `page_gone`: their page is gone): a message taken later puts a section on the
    /// page again.
    async fn off_the_page(
        &self,
        st: &mut State,
        p: &Plenum,
        key: &str,
        left: bool,
        page_gone: bool,
    ) -> Result<()> {
        let fm = filing(st, p, key);
        fm.created = false;
        fm.pairs.clear();
        fm.writing = None;
        fm.notice = None;
        fm.ahead = false;
        fm.unwritten = false;
        fm.left = left;
        fm.seen = None;
        fm.misses = 0;
        if page_gone {
            fm.page = None;
            fm.day_page = false;
            fm.doc_id = uuid::Uuid::new_v4().to_string();
        }
        self.save(st).await
    }

    /// `!minutes migrate [apply]` (admin chat, CHAT-MINUTES.md §11): the chat minutes that are
    /// still a document of their own, from before they were a section of the meeting's page.
    /// Without `apply` only listed (a dry run: nothing is written). With it, a copy the bot
    /// alone wrote moves: its messages become the section of the meeting's page (a copy filed
    /// by its day becomes that day's page itself), then the copy is archived (restorable, never
    /// deleted). A copy someone changed in the wiki is only named: the bot merges nothing by
    /// title or date and overwrites nothing a person wrote.
    pub(super) async fn migrate(&self, apply: bool, now: DateTime<Utc>) -> String {
        let mut st = self.state.lock().await;
        let mut lines: Vec<String> = Vec::new();
        let (mut moved, mut conflicts, mut failed) = (0, 0, 0);
        for p in &self.plenums {
            let keys: Vec<String> = (st.minutes.plenums.get(&p.key))
                .map(|pm| {
                    (pm.filings.iter())
                        .filter(|(_, f)| f.has_own_copy() || f.old_copy.is_some())
                        .map(|(k, _)| k.clone())
                        .collect()
                })
                .unwrap_or_default();
            for key in keys {
                match self.migrate_one(&mut st, p, &key, apply, now).await {
                    Ok(Migration::Moved(line)) => {
                        moved += 1;
                        lines.push(format!("• {line}"));
                    }
                    Ok(Migration::Conflict(line)) => {
                        conflicts += 1;
                        lines.push(format!("• ⚠️ {line}"));
                    }
                    Err(e) => {
                        failed += 1;
                        warn!(plenum = %p.key, filing = %key, "Migrating chat minutes: {e:#}");
                        lines.push(format!("• ❌ {} {key}: {e}", p.name));
                    }
                }
            }
        }
        self.save_or_log(&st).await;
        if lines.is_empty() {
            return "✅ No chat minutes are a document of their own: nothing to migrate."
                .to_owned();
        }
        let head = if apply {
            format!("📦 Chat minutes migrated: {moved} moved into their page, {conflicts} left as they are, {failed} failed (tried again with the same command).")
        } else {
            format!("🔎 Dry run, nothing changed: {moved} would move into their page, {conflicts} are left as they are. `!minutes migrate apply` does it.")
        };
        format!("{head}\n\n{}", lines.join("\n"))
    }

    async fn migrate_one(
        &self,
        st: &mut State,
        p: &Plenum,
        key: &str,
        apply: bool,
        now: DateTime<Utc>,
    ) -> Result<Migration> {
        let f = filing(st, p, key).clone();
        let what = format!("{} {}", p.name, f.day.format("%Y-%m-%d"));
        // moved before, its copy not archived yet
        if let Some(old) = f.old_copy.clone() {
            if f.adopted || f.away {
                // the page took no section (archived or deleted meanwhile): the copy stays
                return Ok(Migration::Conflict(format!(
                    "{what}: its page took no section (archived or deleted there), so its copy \
                     is left as it is: {}",
                    f.url
                        .as_deref()
                        .map_or_else(String::new, |u| self.wiki.link(u))
                )));
            }
            if !f.created {
                // the section is not written yet: the ticks write it (pending)
                return Ok(Migration::Moved(format!(
                    "{what}: the section is still being written; the copy is archived after it"
                )));
            }
            if apply {
                self.wiki.archive(&old).await?;
                filing(st, p, key).old_copy = None;
                self.save(st).await?;
            }
            return Ok(Migration::Moved(format!(
                "{what}: in its page; the old copy {}",
                if apply {
                    "archived"
                } else {
                    "would be archived"
                }
            )));
        }
        let Some(copy) = self.wiki.doc(&f.doc_id).await? else {
            return Ok(Migration::Conflict(format!(
                "{what}: its copy is gone from the wiki (deleted by someone); nothing to move"
            )));
        };
        let link = self.wiki.link(&copy.url);
        let ours =
            !f.adopted && !copy.archived && f.written == Some(former::fingerprint(&copy.text));
        // moved already, the state not saved (a crash in between): finished now
        let moved_already = !ours && !f.adopted && !copy.archived && key.starts_with("day:") && {
            let active: Vec<&Taken> = f.active().collect();
            let body = minutes::section_body(&active, self.tz, p.room.as_str(), &p.name);
            (page::chat_section(&copy.text))
                .is_some_and(|s| merge::merge(&[], &body, "").is(&copy.text[s.body]))
        };
        if moved_already {
            if apply {
                let active: Vec<&Taken> = f.active().collect();
                let body = minutes::section_body(&active, self.tz, p.room.as_str(), &p.name);
                let now_body = (page::chat_section(&copy.text))
                    .map(|s| copy.text[s.body].to_owned())
                    .unwrap_or_default();
                let title = format!("{} {}", p.name, f.day.format("%Y-%m-%d"));
                self.wiki.rename(&copy.id, &title).await?;
                let fm = filing(st, p, key);
                fm.page = Some(copy.id.clone());
                fm.day_page = true;
                fm.created = true;
                fm.written = None;
                fm.adopted_due = false;
                fm.adopted_told = Default::default();
                fm.pairs = merge::merge(&[], &body, "").pairs(&now_body);
                fm.seen = Some(minutes::exact(&now_body));
                fm.title = Some(title);
                fm.pending = true;
                self.save(st).await?;
            }
            return Ok(Migration::Moved(format!(
                "{what}: its copy is the day's page already"
            )));
        }
        if !ours {
            return Ok(Migration::Conflict(format!("{what}: its copy was changed in the wiki or archived, so it is left as it is: [{}]({link}). Move what matters into the meeting's page by hand, then archive the copy.", copy.title)));
        }
        let active: Vec<&Taken> = f.active().collect();
        if active.is_empty() {
            return Ok(Migration::Conflict(format!(
                "{what}: no message is filed any more; its copy is left as it is: [{}]({link})",
                copy.title
            )));
        }
        let meeting_page = (!key.starts_with("day:"))
            .then(|| st.plenums.get(&p.key))
            .flatten()
            .and_then(|ps| ps.meetings.get(key))
            .filter(|m| m.created)
            .map(|m| m.doc_id.clone());
        match meeting_page {
            Some(page_id) => {
                let Some(page) = self.wiki.doc(&page_id).await? else {
                    return Ok(Migration::Conflict(format!("{what}: the meeting's page is gone from the wiki; its copy is left as it is: [{}]({link})", copy.title)));
                };
                if page::chat_section(&page.text).is_some() {
                    return Ok(Migration::Conflict(format!("{what}: its page has a chat section already; its copy is left as it is: [{}]({link})", copy.title)));
                }
                if !apply {
                    return Ok(Migration::Moved(format!(
                        "{what}: [{}]({link}) → a section of [{}]({}), the copy then archived",
                        copy.title,
                        page.title,
                        self.wiki.link(&page.url)
                    )));
                }
                let fm = filing(st, p, key);
                fm.old_copy = Some(fm.doc_id.clone());
                fm.doc_id = uuid::Uuid::new_v4().to_string();
                fm.page = Some(page_id);
                fm.day_page = false;
                fm.created = false;
                fm.written = None;
                fm.pending = true;
                fm.adopted_due = false;
                fm.adopted_told = Default::default();
                self.save(st).await?;
                self.sync_section(st, p, key, now).await?;
                if !filing(st, p, key).created {
                    return Ok(Migration::Conflict(format!("{what}: the section could not be written onto its page; its copy is left as it is: [{}]({link})", copy.title)));
                }
                filing(st, p, key).pending = false;
                self.save(st).await?;
                let old = filing(st, p, key).old_copy.clone().unwrap_or_default();
                self.wiki.archive(&old).await?;
                filing(st, p, key).old_copy = None;
                self.save(st).await?;
                Ok(Migration::Moved(format!(
                    "{what}: now a section of [{}]({}); the copy archived",
                    page.title,
                    self.wiki.link(&page.url)
                )))
            }
            None => {
                // filed by its day: the copy becomes the day's page (renamed, its text the
                // section), replaced only while it reads as the bot left it
                let title = format!("{} {}", p.name, f.day.format("%Y-%m-%d"));
                if !apply {
                    return Ok(Migration::Moved(format!(
                        "{what}: [{}]({link}) → the day's page \"{title}\"",
                        copy.title
                    )));
                }
                let room = p.room.as_str();
                let body = minutes::section_body(&active, self.tz, room, &p.name);
                let notice = minutes::section_notice(&active, self.tz, room, false);
                let merged = merge::merge(&[], &body, "");
                let text = minutes::day_page_text(&p.name, f.day, &page::section(&notice, &body));
                if !self.wiki.patch(&copy.id, &copy.text, &text).await? {
                    return Ok(Migration::Conflict(format!(
                        "{what}: its copy changed while it was moved; left as it is: [{}]({link})",
                        copy.title
                    )));
                }
                self.wiki.rename(&copy.id, &title).await?;
                let back = (self.wiki.doc(&copy.id).await?).context("the copy vanished")?;
                let now_body = (page::chat_section(&back.text))
                    .map(|s| back.text[s.body].to_owned())
                    .context("the day's page has no section after the move")?;
                let fm = filing(st, p, key);
                fm.page = Some(copy.id.clone());
                fm.day_page = true;
                fm.created = true;
                fm.written = None;
                fm.adopted_due = false;
                fm.adopted_told = Default::default();
                fm.pairs = merged.pairs(&now_body);
                fm.notice = Some(notice);
                fm.seen = Some(minutes::exact(&now_body));
                fm.title = Some(title.clone());
                fm.pending = true;
                self.save(st).await?;
                Ok(Migration::Moved(format!(
                    "{what}: its copy is now the day's page \"{title}\""
                )))
            }
        }
    }

    /// The section into a page that has none: below the result marker (so the result box
    /// comes above it at the close), else above the page's topics, else at its end.
    async fn insert_section(&self, doc: &Doc, section: &str) -> Result<()> {
        if doc.text.contains(page::RESULT_MARKER)
            && self
                .wiki
                .patch(
                    &doc.id,
                    page::RESULT_MARKER,
                    &format!("{}\n\n{section}", page::RESULT_MARKER),
                )
                .await?
        {
            return Ok(());
        }
        if let Some(line) = page::topics_heading_line(&doc.text) {
            if self
                .wiki
                .patch(&doc.id, &line, &format!("{section}\n\n{line}"))
                .await?
            {
                return Ok(());
            }
        }
        self.wiki.append(&doc.id, &format!("\n\n{section}")).await
    }

    /// The section is the page's own text from now on (dissolved by people): the bot writes it
    /// no more and follows it no more. `due`: a change
    /// of a message did not reach it, so the thread hears it (once).
    async fn release(&self, st: &mut State, p: &Plenum, key: &str, due: bool) -> Result<()> {
        let fm = filing(st, p, key);
        fm.adopted = true;
        fm.adopted_due |= due;
        fm.writing = None;
        fm.unwritten = false;
        self.save(st).await
    }

    /// The page is archived or deleted in the wiki: nothing can be written. The filing waits
    /// (its messages still count for the plenum's lists) and the page is looked for at every
    /// check; restored, the section follows its messages again. `due`: a change of a message
    /// did not reach it, so the thread hears it (once).
    async fn away(
        &self,
        st: &mut State,
        p: &Plenum,
        key: &str,
        due: bool,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let fm = filing(st, p, key);
        fm.away = true;
        fm.adopted_due |= due;
        if due {
            // a message changed that the page cannot take: its messages are what counts now
            // (AWAY says so), also where people had changed the section before (`ahead`,
            // read with their changes again when the page is back)
            fm.read = messages_read(fm);
        }
        fm.writing = None;
        fm.unwritten = false;
        // (the section is not seen: seen again, it is brought in line)
        fm.seen = None;
        fm.checked_at = Some(now);
        self.save(st).await
    }

    /// The pages of chat minutes read for changes people made to their section (no event
    /// says so): every [`SECTION_CHECK_EVERY`], for [`SECTION_WATCH`] after the minutes'
    /// last change. A section that reads otherwise is brought in line at this tick
    /// (`pending`): the plenum's lists and the thread follow the page.
    pub(super) async fn check_sections(&self, st: &mut State, p: &Plenum, now: DateTime<Utc>) {
        let due: Vec<(String, String)> = (st.minutes.plenums.get(&p.key))
            .map(|pm| {
                (pm.filings.iter())
                    .filter(|(_, f)| (f.created || f.away) && !f.adopted && !f.pending)
                    // (withdrawn while the page was away: it comes off when the page is back)
                    .filter(|(_, f)| f.has_active() || f.away)
                    .filter(|(_, f)| {
                        f.checked_at
                            .is_none_or(|at| now - at >= SECTION_CHECK_EVERY)
                    })
                    .filter(|(_, f)| {
                        let last = (f.changed_at.map(|at| at.date_naive()))
                            .map_or(f.day, |d| d.max(f.day));
                        now.date_naive() - last < SECTION_WATCH
                    })
                    .filter_map(|(k, f)| Some((k.clone(), f.page.clone()?)))
                    .collect()
            })
            .unwrap_or_default();
        if due.is_empty() {
            return;
        }
        for (key, page_id) in due {
            let doc = match self.wiki.doc(&page_id).await {
                Ok(d) => d,
                Err(e) => {
                    tracing::debug!(plenum = %p.key, filing = %key, "Reading the page of chat minutes: {e:#}");
                    continue;
                }
            };
            let seen = doc
                .as_ref()
                .filter(|d| !d.archived)
                .and_then(|d| page::chat_section(&d.text).map(|s| minutes::exact(&d.text[s.body])));
            let back = doc.as_ref().is_some_and(|d| !d.archived);
            let fm = filing(st, p, &key);
            fm.checked_at = Some(now);
            if seen != fm.seen {
                info!(plenum = %p.key, filing = %key, "The chat minutes' section was changed in the wiki");
                fm.pending = true;
            } else if fm.unwritten || (fm.away && back) {
                fm.pending = true;
            }
        }
        self.save_or_log(st).await;
    }

    /// The thread reply to message `i` of a filing as it is now.
    fn receipt_text(&self, st: &State, p: &Plenum, key: &str, i: usize) -> String {
        let f = &st.minutes.plenums[&p.key].filings[key];
        let t = &f.messages[i];
        let m = st.plenums.get(&p.key).and_then(|ps| ps.meetings.get(key));
        let shared = m.map_or(p.publication, |m| publication(p, m));
        let link = (shared != Publication::Confidential)
            .then(|| f.url.as_deref().map(|u| self.wiki.link(u)))
            .flatten();
        let read = minutes::read(&t.text);
        minutes::receipt(&Receipt {
            plenum: &p.name,
            meeting: m.and_then(|m| m.start).map(schedule::describe_meeting),
            day: f.day,
            link,
            read: &read,
            house_reads: p.access == Access::Members,
            withdrawn: t.withdrawn.is_some(),
            unused_day: minutes::unused_day(&t.text, self.today(t.posted_at), f.day),
            messages: f.active().count(),
            ahead: f.ahead && f.created && !f.adopted,
            unwritten: f.unwritten,
            left: f.left || f.left_of.contains(&t.event),
            released: f.adopted,
            away: f.away,
        })
    }

    /// Each message's reaction and thread reply (CHAT-MINUTES.md §6), once; a reply whose text changed is
    /// edited (pings nobody). A copy that became the wiki's is said once.
    /// The 📥 on each message filed and not marked yet (once).
    async fn react(&self, st: &mut State, p: &Plenum, key: &str) -> Result<()> {
        let n = filing(st, p, key).messages.len();
        for i in 0..n {
            let t = filing(st, p, key).messages[i].clone();
            if t.withdrawn.is_none() && !t.reaction.done {
                let txn = filing(st, p, key).messages[i].reaction.txn();
                self.save(st).await?;
                let reaction = self.chat.react(&p.room, &t.event, FILED, &txn).await?;
                let tm = &mut filing(st, p, key).messages[i];
                tm.reaction.done = true;
                tm.reaction_event = Some(reaction);
                self.save(st).await?;
            }
        }
        Ok(())
    }

    async fn answer_messages(&self, st: &mut State, p: &Plenum, key: &str) -> Result<()> {
        self.react(st, p, key).await?;
        let n = filing(st, p, key).messages.len();
        for i in 0..n {
            let t = filing(st, p, key).messages[i].clone();
            // `undo`: the message is no minutes, so the mark on it goes (a deleted message has
            // none any more, a moved one keeps its own)
            if let (Some(Withdrawn::Undone), Some(reaction)) = (t.withdrawn, &t.reaction_event) {
                let txn = format!("plenum-unreact-{reaction}");
                self.chat.unreact(&p.room, reaction, &txn).await?;
                let tm = &mut filing(st, p, key).messages[i];
                tm.reaction_event = None;
                // taken again later, it is marked anew
                tm.reaction = Default::default();
                self.save(st).await?;
            }
            let text = self.receipt_text(st, p, key, i);
            match t.receipt_message {
                // never answered (or moved on, with its reply): nothing to say
                None if t.withdrawn.is_some() => {}
                None => {
                    let txn = filing(st, p, key).messages[i].receipt.txn();
                    self.save(st).await?;
                    let event = (self.chat)
                        .reply(&p.room, &t.thread, &t.event, &text, &txn)
                        .await?;
                    let tm = &mut filing(st, p, key).messages[i];
                    tm.receipt_message = Some(LinkMessage {
                        event,
                        text,
                        edits: 0,
                    });
                    tm.receipt.done = true;
                    self.save(st).await?;
                }
                Some(mut sent) if sent.text != text => {
                    sent.edits += 1;
                    let txn = format!("plenum-edit-{}-{}", sent.event, sent.edits);
                    filing(st, p, key).messages[i].receipt_message = Some(sent.clone());
                    self.save(st).await?;
                    self.chat.edit(&p.room, &sent.event, &text, &txn).await?;
                    sent.text = text;
                    filing(st, p, key).messages[i].receipt_message = Some(sent);
                    self.save(st).await?;
                }
                Some(_) => {}
            }
        }
        // changes of a message that did not go in: said once, with the lines
        let f = filing(st, p, key).clone();
        if !f.skipped.is_empty() {
            if let Some(last) = f.active().max_by_key(|t| t.text_at) {
                let m = st.plenums.get(&p.key).and_then(|ps| ps.meetings.get(key));
                let shared = m.map_or(p.publication, |m| publication(p, m));
                let link = (shared != Publication::Confidential)
                    .then(|| f.url.as_deref().map(|u| self.wiki.link(u)))
                    .flatten();
                let text = minutes::not_carried(&f.skipped, link.as_deref());
                // the same lines are the same transaction: sent once whatever fails after
                let txn = format!("plenum-skipped-{}-{:x}", last.event, minutes::exact(&text));
                (self.chat)
                    .reply(&p.room, &last.thread, &last.event, &text, &txn)
                    .await?;
            }
            filing(st, p, key).skipped.clear();
            self.save(st).await?;
        }
        let f = filing(st, p, key);
        if (f.adopted || f.away || f.has_own_copy()) && f.adopted_due && !f.adopted_told.done {
            let Some(last) = f.active().max_by_key(|t| t.text_at).cloned() else {
                return Ok(());
            };
            let text = match (f.adopted, f.away) {
                (true, _) => ADOPTED,
                (false, true) => AWAY,
                (false, false) => LEGACY,
            };
            let txn = f.adopted_told.txn();
            self.save(st).await?;
            (self.chat)
                .reply(&p.room, &last.thread, &last.event, text, &txn)
                .await?;
            filing(st, p, key).adopted_told.done = true;
            self.save(st).await?;
        }
        Ok(())
    }

    /// The plenum a minutes command is for: the named one, the room's only one, or the one the
    /// minutes name in their first line.
    fn plenum_for(
        &self,
        st: &State,
        room: &RoomId,
        key: Option<&str>,
        body: Option<&str>,
    ) -> Result<Plenum, String> {
        let here = self.plenums_in(room);
        if key.is_none() && here.len() > 1 {
            if let Some(body) = body {
                let named: Vec<&&Plenum> = (here.iter())
                    .filter(|p| minutes::names_plenum(body, &p.key, &p.name))
                    .collect();
                if let [one] = named.as_slice() {
                    return Ok(self.effective(st, one));
                }
            }
        }
        self.pick(room, key).map(|p| self.effective(st, p))
    }

    /// `!minutes` as a reply (with a day: for the meeting of that day), or `!minutes` and a
    /// line break. The answer is empty when the reaction and the thread reply say it all.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn take_command(
        &self,
        st: &mut State,
        room: &RoomId,
        sender: &Sender,
        key: Option<&str>,
        when: Option<When>,
        origin: Origin,
        now: DateTime<Utc>,
    ) -> String {
        if !self.minutes.from_chat {
            return OFF.to_owned();
        }
        let (m, by) = match (origin.this, origin.replied) {
            (Some(this), _) => (this, None),
            (None, Some(replied)) => {
                let by = (replied.sender != sender.id).then_some(sender);
                (replied, by)
            }
            (None, None) => {
                return "Answer the minutes message with `!minutes` (or `!minutes <day>` for the \
                        meeting of that day), or write `!minutes`, a line break and the minutes."
                    .to_owned()
            }
        };
        let p = match self.plenum_for(st, room, key, Some(&m.body)) {
            Ok(p) => p,
            Err(e) => return e,
        };
        if let Some((old, i)) = self.find_taken(st, &p, &m.event) {
            let t = st.minutes.plenums[&p.key].filings[&old].messages[i].clone();
            if when.is_some() {
                return self.move_minutes(st, &p, sender, &old, i, when, now).await;
            }
            if t.withdrawn.is_none() && t.text == m.body {
                return "📥 That message is filed already (see its thread).".to_owned();
            }
            if t.withdrawn.is_none() {
                // it reads otherwise now (an edit the bot never saw): followed like an edit
                let f = filing(st, &p, &old);
                let tm = &mut f.messages[i];
                tm.text = m.body.clone();
                tm.text_at = tm.text_at.max(now);
                f.pending = true;
                f.changed_at = Some(now);
                if (f.adopted || f.away || f.has_own_copy()) && !f.adopted_told.done {
                    f.adopted_due = true;
                }
                if let Err(e) = self.save(st).await {
                    error!("{e:#}");
                    return "⚠️ That could not be saved just now. Please try again.".to_owned();
                }
                info!(plenum = %p.key, filing = %old, "Chat minutes updated from the message as it reads now");
                if let Err(e) = self.file(st, &p, &old, now).await {
                    warn!(plenum = %p.key, filing = %old, "Filing chat minutes (again at the next tick): {e:#}");
                }
                return "📥 Updated from the message as it reads now.".to_owned();
            }
            // withdrawn before: taken again
            let tm = &mut filing(st, &p, &old).messages[i];
            tm.withdrawn = None;
            tm.taken_by = by.map(|s| s.id.to_string()).or(tm.taken_by.take());
            filing(st, &p, &old).pending = true;
            filing(st, &p, &old).changed_at = Some(now);
            if let Err(e) = self.save(st).await {
                error!("{e:#}");
                return "⚠️ That could not be saved just now. Please try again.".to_owned();
            }
            if let Err(e) = self.file(st, &p, &old, now).await {
                warn!(plenum = %p.key, filing = %old, "Filing chat minutes (again at the next tick): {e:#}");
            }
            return String::new();
        }
        match self.take(st, &p, m, by, when, now).await {
            Ok(key) if st.minutes.plenums[&p.key].filings[&key].pending => {
                "📥 Noted. The wiki does not answer just now: the minutes are filed as soon as it does."
                    .to_owned()
            }
            Ok(_) => String::new(),
            Err(why) => why,
        }
    }

    /// `!minutes <day>` as a reply to filed minutes: they move to the meeting of that day;
    /// both copies are written anew.
    #[allow(clippy::too_many_arguments)]
    async fn move_minutes(
        &self,
        st: &mut State,
        p: &Plenum,
        sender: &Sender,
        old: &str,
        i: usize,
        when: Option<When>,
        now: DateTime<Utc>,
    ) -> String {
        let t = st.minutes.plenums[&p.key].filings[old].messages[i].clone();
        if !self.may_withdraw(p, &t, sender) {
            return "⛔ Only who posted the minutes, who filed them, the organizers or the admins \
                    move them."
                .to_owned();
        }
        if let Some(why) = self.over_the_limit(st, p, now) {
            return why;
        }
        let (key, day) = match self.place(st, p, &t.text, t.posted_at, when, now) {
            Ok(place) => place,
            Err(why) => return why,
        };
        if key == old {
            return "📥 They are filed there already.".to_owned();
        }
        {
            let tm = &mut filing(st, p, old).messages[i];
            tm.withdrawn = Some(Withdrawn::Moved);
            // the thread reply goes along (edited there), the old filing says nothing
            tm.receipt_message = None;
            tm.receipt.done = true;
        }
        filing(st, p, old).pending = true;
        filing(st, p, old).changed_at = Some(now);
        let pm = st.minutes.plenums.get_mut(&p.key).expect("above");
        let f = pm
            .filings
            .entry(key.clone())
            .or_insert_with(|| Filing::new(day));
        f.messages.push(Taken {
            withdrawn: None,
            ..t
        });
        f.pending = true;
        f.changed_at = Some(now);
        pm.taken.push(now);
        if let Err(e) = self.save(st).await {
            error!("{e:#}");
            return "⚠️ That could not be saved just now. Please try again.".to_owned();
        }
        info!(plenum = %p.key, from = %old, to = %key, "Chat minutes moved");
        for k in [old, key.as_str()] {
            if let Err(e) = self.file(st, p, k, now).await {
                warn!(plenum = %p.key, filing = %k, "Filing chat minutes (again at the next tick): {e:#}");
            }
        }
        String::new()
    }

    /// `!minutes undo`: the message it answers (else the sender's latest minutes) is no
    /// minutes. For its sender, who took it, the organizers and the admins.
    pub(super) async fn undo_command(
        &self,
        st: &mut State,
        room: &RoomId,
        sender: &Sender,
        key: Option<&str>,
        replied: Option<ChatMessage>,
        now: DateTime<Utc>,
    ) -> String {
        if !self.minutes.from_chat {
            return OFF.to_owned();
        }
        let plenums: Vec<Plenum> = match key {
            Some(_) => match self.pick(room, key) {
                Ok(p) => vec![self.effective(st, p)],
                Err(e) => return e,
            },
            None => (self.plenums_in(room).into_iter())
                .map(|p| self.effective(st, p))
                .collect(),
        };
        let me = sender.id.as_str();
        let mut found: Option<(Plenum, String, usize, DateTime<Utc>)> = None;
        for p in &plenums {
            let Some(pm) = st.minutes.plenums.get(&p.key) else {
                continue;
            };
            for (k, f) in &pm.filings {
                for (i, t) in f.messages.iter().enumerate() {
                    let hit = match &replied {
                        Some(r) => t.event == r.event && t.withdrawn != Some(Withdrawn::Moved),
                        None => {
                            t.withdrawn.is_none()
                                && (t.sender == me || t.taken_by.as_deref() == Some(me))
                        }
                    };
                    if hit && found.as_ref().is_none_or(|(.., at)| t.posted_at > *at) {
                        found = Some((p.clone(), k.clone(), i, t.posted_at));
                    }
                }
            }
        }
        let Some((p, k, i, _)) = found else {
            return "There are no minutes of yours to withdraw here. Answer the minutes message \
                    with `!minutes undo`."
                .to_owned();
        };
        let t = st.minutes.plenums[&p.key].filings[&k].messages[i].clone();
        if !self.may_withdraw(&p, &t, sender) {
            return "⛔ Only who posted the minutes, who filed them, the organizers or the admins \
                    withdraw them."
                .to_owned();
        }
        if t.withdrawn.is_some() {
            return "That message is withdrawn already.".to_owned();
        }
        filing(st, &p, &k).messages[i].withdrawn = Some(Withdrawn::Undone);
        filing(st, &p, &k).pending = true;
        filing(st, &p, &k).changed_at = Some(now);
        if let Err(e) = self.save(st).await {
            error!("{e:#}");
            filing(st, &p, &k).messages[i].withdrawn = None;
            return "⚠️ That could not be saved just now. Please try again.".to_owned();
        }
        info!(plenum = %p.key, filing = %k, "Chat minutes withdrawn (!minutes undo)");
        if let Err(e) = self.file(st, &p, &k, now).await {
            warn!(plenum = %p.key, filing = %k, "Filing chat minutes (again at the next tick): {e:#}");
        }
        "↩️ Withdrawn: that message is no longer filed as minutes.".to_owned()
    }
}

#[cfg(test)]
pub(crate) mod tests;
