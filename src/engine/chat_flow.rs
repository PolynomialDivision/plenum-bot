//! Minutes from the chat (docs/CHAT-MINUTES.md): a message that is minutes is taken, copied
//! into a document of its own below the meeting's page, followed when it is edited or deleted,
//! and read for decisions, tasks and postponed topics. The engine's steps for it, in an `impl`
//! of their own; `engine.rs` calls them from its tick, its close and its commands.
//!
//! As everywhere in the bot, every step saves before its side effect: the copy's document ID
//! before it is made, each transaction ID before it is sent. What is left to do is marked
//! (`Filing::pending`) and tried again at every tick, so a wiki or a homeserver that fails
//! holds nothing up for good and a restart repeats nothing.

use super::*;
use crate::{
    commands::When,
    minutes::{self, Receipt},
    state::{DoneTask, Filing, PlenumState, Read, Taken, Withdrawn},
};

/// The reaction to a message that was filed.
pub const FILED: &str = "📥";

/// Messages taken per plenum and day at most (a bridge or a loop cannot flood the wiki).
const TAKES_A_DAY: usize = 10;

/// A meeting waiting for chat minutes reads its page for a result at most this often.
const WAIT_CHECK_EVERY: Duration = Duration::minutes(15);

/// Chat minutes close their meeting once they have not changed for this long (the first
/// version of a message is rarely the last).
pub(super) const QUIET: Duration = Duration::minutes(60);

/// The PDF of a meeting with chat minutes: the page, then their copy as of `made` (with the
/// copy's line who posted it and when; the rest of its notice is the wiki's, and the PDF
/// leaves notices out).
pub(super) fn pdf_source(page: &str, copy: &str, made: DateTime<Utc>, tz: Tz) -> String {
    if copy.trim().is_empty() {
        return page.to_owned();
    }
    let copy = copy.trim_start();
    let copy = match copy
        .strip_prefix(":::info\n")
        .and_then(|c| c.split_once("\n:::"))
    {
        Some((notice, rest)) => {
            let who = notice.lines().next().unwrap_or_default();
            format!("{who}\n\n{}", rest.trim_start_matches('\n'))
        }
        None => copy.to_owned(),
    };
    format!(
        "{page}\n\n---\n\n## Chat minutes as of {}\n\n{copy}",
        minutes::when(made, tz)
    )
}

/// How the automatic template message starts once it is shortened.
const TEMPLATE_SHORT: &str = "📋 Template for";

const OFF: &str = "Minutes from the chat are not switched on for this bot (`[minutes] from_chat`): write them on the meeting's page in the wiki.";

const ADOPTED: &str = "✏️ The copy in the wiki was changed there (edited, archived or deleted), so it is the wiki's now: I no longer change it when this message is edited.";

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
            if f.adopted && !f.adopted_told.done {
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
        // a copy that is the wiki's does not take this message: its thread hears it
        if f.adopted && !f.adopted_told.done {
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
        let f = filing(st, p, key);
        f.read = (f.active())
            .map(|t| minutes::read(&t.text))
            .fold(Read::default(), |all, r| all.union(&r));
        // 📥 at once: a wiki that is down holds up no sign of life (tried again below)
        if let Err(e) = self.react(st, p, key).await {
            warn!(plenum = %p.key, filing = %key, "Reacting to chat minutes (again at the next tick): {e:#}");
        }
        self.write_copy(st, p, key).await?;
        self.answer_messages(st, p, key).await?;
        // a meeting closed already, or none: applied now (else its close does it)
        let open = (st.plenums.get(&p.key))
            .and_then(|ps| ps.meetings.get(key))
            .is_some_and(|m| !m.close.done && !m.cancelled && !m.skipped);
        if !open {
            self.apply(st, p, key, now).await?;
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
            "📋 The template for {} on {when}: copy the next message, fill it in, post it.",
            p.name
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

    /// The close of a meeting with chat minutes is done: what of them it applied, and the link
    /// to their copy on the page (in the result box, else a line of its own).
    pub(super) async fn closed_with_chat(
        &self,
        st: &mut State,
        p: &Plenum,
        key: &str,
        page_doc: &Doc,
        f: &Filing,
        link: &str,
    ) -> Result<()> {
        if !f.noted_on_page {
            if let Some(url) = f.url.as_deref().filter(|u| !page_doc.text.contains(*u)) {
                let title = f.title.clone().unwrap_or_default();
                let line = format!(
                    "\n\n📥 Chat minutes: [{}]({})",
                    minutes::literal(&title),
                    self.wiki.link(url)
                );
                self.wiki.append(&page_doc.id, &line).await?;
            }
        }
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

    /// Chat minutes of a meeting closed already, or of none (CHAT-MINUTES.md §7 "After the
    /// close"): the plenum's lists follow what they say now. Decisions replace theirs (a block
    /// in the decision list when they changed, "updated" after the first), tasks join or leave
    /// the open ones and done lines close them, new postponed topics wait for the next page; a
    /// closed page gets the link to the copy once.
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
        let copy_link = f.url.as_deref().map(|u| self.wiki.link(u));
        let link = match (&f.applied_link, &m, &copy_link) {
            (Some(l), ..) => l.clone(),
            (None, Some(m), _) => self.link_of(m),
            (None, None, Some(l)) => l.clone(),
            // nothing was applied and there is no copy (withdrawn before it was made)
            (None, None, None) => return Ok(()),
        };
        let old = f.applied.clone().unwrap_or_default();
        let open_until = self.latest_open_page(st, p, None);
        let shared = m.as_ref().map_or(p.publication, |m| publication(p, m));
        let day = f.day;
        // a closed page: the link to the copy, once
        if let (Some(m), Some(copy), false) = (&m, &copy_link, f.noted_on_page) {
            if f.has_active() {
                if let Some(page_doc) = self.wiki.doc(&m.doc_id).await? {
                    let path = f.url.clone().unwrap_or_default();
                    if !page_doc.text.contains(&path) {
                        let title = f.title.clone().unwrap_or_default();
                        let line = format!(
                            "\n\n📥 Chat minutes: [{}]({copy})",
                            minutes::literal(&title)
                        );
                        self.wiki.append(&m.doc_id, &line).await?;
                    }
                }
                filing(st, p, key).noted_on_page = true;
                self.save(st).await?;
            }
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
            let heading = if first {
                format!("### [{}]({link})", minutes::literal(&title))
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
            // after a crash between the append and the save, the block is there already
            if !decisions.text.contains(&heading[4..]) {
                self.wiki
                    .append(&decisions.id, &format!("\n\n{block}"))
                    .await?;
            }
            filing(st, p, key).listed = Some(new.decisions.clone());
            self.save(st).await?;
        }
        let ps = st.plenums.entry(p.key.clone()).or_default();
        let carried = |text: &String| Carried {
            text: text.clone(),
            date: day,
            link: link.clone(),
        };
        // the overview's latest decisions
        (ps.decisions).retain(|d| !(d.link == link && old.decisions.contains(&d.text)));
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
        let closed: Vec<String> = (ps.open_tasks.iter())
            .filter(|t| new.done.iter().any(|d| minutes::closes(d, &t.text)))
            .map(|t| t.text.clone())
            .collect();
        ps.open_tasks.retain(|t| !closed.contains(&t.text));
        if let Some(until) = open_until {
            remember_done(ps, closed, until);
        }
        // new postponed topics
        let from = match &m {
            Some(m) => m.start.context("a meeting without a start")?,
            None => MeetingKey(day.and_time(chrono::NaiveTime::MIN)),
        };
        let fresh: Vec<String> = (new.postponed.iter())
            .filter(|l| !old.postponed.contains(l))
            .cloned()
            .collect();
        self.keep_postponed(st, p, &fresh, &[], from, &link, shared);
        // the new tasks onto the next page when it is open already: its close reads the open
        // tasks from it, and would drop what it never had (before `applied` is saved, so a
        // wiki that fails here is tried again)
        let added: Vec<Carried> = (st.plenums[&p.key].open_tasks.iter())
            .filter(|t| new.tasks.contains(&t.text) && !old.tasks.contains(&t.text))
            .cloned()
            .collect();
        self.tasks_onto_next_page(st, p, from, &added).await?;
        let fm = filing(st, p, key);
        fm.applied = Some(new);
        fm.applied_link = Some(link);
        info!(plenum = %p.key, filing = %key, "Chat minutes applied to the plenum's lists");
        self.save(st).await
    }

    /// The copy's title: the meeting's page's, else by the day.
    fn copy_title(&self, st: &State, p: &Plenum, key: &str, f: &Filing) -> String {
        let page = (st.plenums.get(&p.key))
            .and_then(|ps| ps.meetings.get(key))
            .filter(|m| m.created)
            .and_then(|m| m.title.clone());
        match page {
            Some(t) => format!("{}: Chat minutes", t.trim_end_matches(CANCELLED)),
            None => format!("{} {}: Chat minutes", p.name, f.day.format("%Y-%m-%d")),
        }
    }

    /// `(collection, parent)` for a new copy: below the meeting's page, else below
    /// "<Name>: Minutes".
    async fn copy_place(&self, st: &mut State, p: &Plenum, key: &str) -> Result<(String, String)> {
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
        let page = (ps.meetings.get(key))
            .filter(|m| m.created)
            .map(|m| m.doc_id.clone());
        if let Some(page) = page {
            if self.wiki.doc(&page).await?.is_some() {
                return Ok((collection, page));
            }
        }
        Ok((collection, protocols))
    }

    /// The copy as the messages say now (CHAT-MINUTES.md §2): made, replaced while it is still the
    /// bot's text, left alone once someone changed or deleted it, into the trash when no
    /// message is left.
    async fn write_copy(&self, st: &mut State, p: &Plenum, key: &str) -> Result<()> {
        let f = filing(st, p, key).clone();
        if !f.has_active() {
            if f.created {
                if !f.adopted {
                    // looked at first: gone already, or no longer the bot's, it is left
                    match self.wiki.doc(&f.doc_id).await? {
                        None => {}
                        Some(d)
                            if d.archived
                                || ![f.written, f.trying]
                                    .contains(&Some(former::fingerprint(&d.text))) =>
                        {
                            info!(plenum = %p.key, filing = %key, "Chat minutes withdrawn: their copy was changed in the wiki, so it is left there");
                        }
                        Some(_) => {
                            self.wiki.delete(&f.doc_id).await?;
                            info!(plenum = %p.key, filing = %key, "Chat minutes withdrawn: their copy is in the wiki's trash");
                        }
                    }
                }
                // a message taken later gets a copy of its own
                *filing(st, p, key) = Filing {
                    messages: f.messages,
                    listed: f.listed,
                    applied: f.applied,
                    noted_on_page: f.noted_on_page,
                    pending: true,
                    ..Filing::new(f.day)
                };
                self.save(st).await?;
            }
            return Ok(());
        }
        if f.adopted {
            return Ok(());
        }
        let active: Vec<&Taken> = f.active().collect();
        let text = minutes::copy_text(&active, self.tz);
        let sent = minutes::exact(&text);
        let title = self.copy_title(st, p, key, &f);
        if !f.created {
            let doc = match self.wiki.doc(&f.doc_id).await? {
                // made before a restart: compared and written below
                Some(d) => {
                    filing(st, p, key).sent = None;
                    d
                }
                None => {
                    let (collection, parent) = self.copy_place(st, p, key).await?;
                    info!(plenum = %p.key, filing = %key, "Creating the copy of chat minutes");
                    let d = self
                        .wiki
                        .create_doc(&f.doc_id, &collection, Some(&parent), &title, &text)
                        .await?;
                    filing(st, p, key).sent = Some(sent);
                    d
                }
            };
            let fm = filing(st, p, key);
            fm.created = true;
            fm.url = Some(doc.url.clone());
            fm.title = Some(doc.title.clone());
            // what the wiki gave back: Outline rewrites Markdown
            fm.written = Some(former::fingerprint(&doc.text));
            self.save(st).await?;
        }
        let f = filing(st, p, key).clone();
        if f.sent == Some(sent) && f.title.as_deref() == Some(title.as_str()) {
            return Ok(());
        }
        let Some(doc) = self.wiki.doc(&f.doc_id).await? else {
            info!(plenum = %p.key, filing = %key, "The copy of chat minutes was deleted in the wiki: not made again");
            filing(st, p, key).adopted = true;
            // a change of the message did not reach the copy: its thread hears it once
            filing(st, p, key).adopted_due = f.sent != Some(sent);
            return self.save(st).await;
        };
        // archived: Outline refuses every write (403), which would fail at every tick
        if doc.archived {
            info!(plenum = %p.key, filing = %key, "The copy of chat minutes was archived in the wiki: it is left as it is");
            filing(st, p, key).adopted = true;
            // a change of the message did not reach the copy: its thread hears it once
            filing(st, p, key).adopted_due = f.sent != Some(sent);
            return self.save(st).await;
        }
        let has = former::fingerprint(&doc.text);
        if f.written != Some(has) {
            if f.trying != Some(has) {
                info!(plenum = %p.key, filing = %key, "The copy of chat minutes was changed in the wiki: it is left as it is");
                filing(st, p, key).adopted = true;
                // a change of the message did not reach the copy: its thread hears it once
                filing(st, p, key).adopted_due = f.sent != Some(sent);
                return self.save(st).await;
            }
            // the bot's own write, whose answer was lost
            filing(st, p, key).written = Some(has);
            self.save(st).await?;
        }
        if f.sent != Some(sent) {
            filing(st, p, key).trying = Some(former::fingerprint(&text));
            self.save(st).await?;
            self.wiki.replace(&doc.id, &text).await?;
            let back = (self.wiki.doc(&doc.id).await?)
                .context("the copy vanished while it was written")?;
            let fm = filing(st, p, key);
            fm.written = Some(former::fingerprint(&back.text));
            fm.sent = Some(sent);
            fm.trying = None;
            self.save(st).await?;
            info!(plenum = %p.key, filing = %key, "The copy of chat minutes follows its messages");
        }
        if doc.title != title {
            self.wiki.rename(&doc.id, &title).await?;
            filing(st, p, key).title = Some(title);
            self.save(st).await?;
        }
        Ok(())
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
        let f = filing(st, p, key);
        if f.adopted && f.adopted_due && !f.adopted_told.done {
            let Some(last) = f.active().max_by_key(|t| t.text_at).cloned() else {
                return Ok(());
            };
            let txn = f.adopted_told.txn();
            self.save(st).await?;
            (self.chat)
                .reply(&p.room, &last.thread, &last.event, ADOPTED, &txn)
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
                if f.adopted && !f.adopted_told.done {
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
