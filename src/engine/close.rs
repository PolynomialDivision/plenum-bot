//! The close of a meeting's minutes: the result box onto the page (the decisions, where the
//! plenum has `decision_summary`), the decisions into the decision list, the open tasks onto
//! the next page. All of it in the wiki: nothing of a close goes into the room.

use super::*;
use crate::{
    result_box::{self, Look, Step},
    state::{BoxLeft, Filing, OwnBox},
};

/// Why the result box is looked at ([`Engine::sync_box`]).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BoxCheck {
    /// The meeting closes: the box is written now.
    Close,
    /// The closed page is read again on its schedule: a change is written once it settled.
    Page,
    /// The page's minutes changed (seen and settled by who calls): written now, also in
    /// place of the box a version before wrote.
    Changed,
}

impl<W: Wiki, C: Chat> Engine<W, C> {
    pub(super) async fn close(
        &self,
        st: &mut State,
        p: &Plenum,
        key: &str,
        now: DateTime<Utc>,
    ) -> Result<()> {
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
        // (what the page itself says: what is followed after the close, `follow.rs`)
        let own = outcome.clone();
        // chat minutes: their decisions and tasks too (docs/CHAT-MINUTES.md); read from the
        // messages while their section is the bot's, from the section once people changed it
        // (the page is the minutes then), not at all once it is no section any more (its text is
        // the page's, read with it)
        let mut chat = self.chat_minutes_of(st, p, key);
        if let Some(f) = chat.as_mut() {
            // (a page that was away is brought in line by `sync_section` first: until then
            // the messages are what is read)
            let ours = f.created && !f.away && f.page.as_deref() == Some(doc_id.as_str());
            let section = page::chat_section(&doc.text).map(|s| &doc.text[s.body]);
            match section {
                // changed in the wiki (seen now, or before): the page is ahead, read there
                Some(body)
                    if ours
                        && (f.ahead
                            || f.adopted
                            || f.seen != Some(crate::minutes::exact(body))) =>
                {
                    f.read = self.section_reading(p, f, body).0;
                    if !f.adopted {
                        // the section's notice and the thread follow at the next tick
                        f.pending |= !f.ahead || f.seen != Some(crate::minutes::exact(body));
                        f.ahead = true;
                    }
                }
                // dissolved: the page's own text, read with the page above
                None if ours => {
                    f.read = crate::state::Read::default();
                    f.adopted = true;
                }
                _ => {}
            }
            // what was seen here is the filing's from now on
            let fm = (st.minutes.plenums.get_mut(&p.key)).and_then(|pm| pm.filings.get_mut(key));
            if let Some(fm) = fm {
                fm.read = f.read.clone();
                fm.ahead = f.ahead;
                fm.adopted = f.adopted;
                fm.pending = f.pending;
            }
        }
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
        // the result box at the page's top, before anything else: written, then seen at a
        // later tick (an API edit can be lost in a race with a browser's save)
        if !meeting(st, p, key).close.result_box {
            // (the chat minutes as just read above are the filing's by now)
            // Once: with a box on its way the close waits for nothing more. What the
            // minutes say differently by then (or a write that did not stay) is the
            // following's, as after any close (`follow.rs`).
            let begun = (meeting(st, p, key).close.decisions_box.as_ref())
                .is_some_and(|b| b.written.is_some() || b.writing.is_some());
            let check = if begun {
                BoxCheck::Page
            } else {
                BoxCheck::Close
            };
            let written = self.sync_box(st, p, key, &doc, now, check).await?;
            if written {
                info!(plenum = %p.key, meeting = %key, "Result box written; the close goes on at the next tick");
                return Ok(());
            }
            meeting(st, p, key).close.result_box = true;
            self.save(st).await?;
        }

        // the decisions into the plenum's list (found or created again)
        if !outcome.decisions.is_empty() {
            let (_, _, decisions) = self.setup(st, p).await?;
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

        if let Some(f) = &chat {
            self.closed_with_chat(st, p, key, f, &link).await?;
        }
        let c = &mut meeting(st, p, key).close;
        c.done = true;
        // the page stays the minutes: what it says from now on is followed (`follow.rs`)
        c.page = Some(crate::state::Followed {
            decisions: own.decisions.clone(),
            tasks: (own.tasks.iter())
                .filter(|t| outcome.tasks.contains(t))
                .cloned()
                .collect(),
            hidden: (own.tasks.iter())
                .filter(|t| !outcome.tasks.contains(t))
                .cloned()
                .collect(),
            ..Default::default()
        });
        c.page_checked_at = Some(now);
        info!(plenum = %p.key, meeting = %key, decisions = outcome.decisions.len(), publication = shared.word(), "Protocol closed");
        self.save(st).await?;
        Ok(())
    }

    /// The result box the minutes of a meeting give now: the decisions the page records and
    /// those of its chat minutes, one result ([`crate::summary`]). None: no decision, so no
    /// box. The page is read without the box itself: the bot never reads its own result.
    fn wanted_box(&self, p: &Plenum, doc: &Doc, chat: Option<&Filing>) -> Option<String> {
        use crate::record::{parse, Source};
        let page = parse(&page::without_box(&doc.text), Source::Wiki);
        let chat = chat.and_then(|f| self.chat_record(p, f, doc));
        let records: Vec<&crate::record::Record> = std::iter::once(&page).chain(&chat).collect();
        crate::summary::result_box(&crate::summary::decisions(&records))
    }

    /// One step for the result box of a meeting's page (`result_box.rs`), `doc` as just read:
    /// a write of the bot seen on the page, or the box written, changed or taken away to
    /// show what the minutes give now. Whether something was written: it counts once a
    /// later look finds it on the page. Nothing happens for a plenum without
    /// `decision_summary` (a box from before stays as it is) and on an archived page.
    pub(super) async fn sync_box(
        &self,
        st: &mut State,
        p: &Plenum,
        key: &str,
        doc: &Doc,
        now: DateTime<Utc>,
        check: BoxCheck,
    ) -> Result<bool> {
        if !p.decision_summary || doc.archived {
            return Ok(false);
        }
        let close = &meeting(st, p, key).close;
        let legacy = close.box_written;
        // a meeting a version before closed has that version's box: looked at only when
        // its minutes change
        let Some(mut own) = (close.decisions_box.clone())
            .or_else(|| (check != BoxCheck::Page).then(OwnBox::default))
        else {
            return Ok(false);
        };
        let chat = self.chat_minutes_of(st, p, key);
        let want = self.wanted_box(p, doc, chat.as_ref());
        let step = result_box::step(
            &mut own,
            &Look {
                page: &doc.text,
                want: want.as_deref(),
                legacy,
                replace_legacy: check == BoxCheck::Changed,
                settle: (check == BoxCheck::Page).then_some(chat_flow::QUIET),
                now,
            },
        );
        if meeting(st, p, key).close.decisions_box.as_ref() != Some(&own) {
            // before the write: what goes out is known after a restart
            meeting(st, p, key).close.decisions_box = Some(own);
            self.save(st).await?;
        }
        match step {
            Step::Rest => Ok(false),
            Step::Insert(text) => {
                self.insert_box(doc, &text).await?;
                Ok(true)
            }
            Step::Replace { find, text } => {
                if !self.wiki.patch(&doc.id, &find, &text).await? {
                    // changed since it was read: the next look sees whose it is now
                    warn!(plenum = %p.key, meeting = %key, "The result box changed while it was written; looked at again");
                }
                Ok(true)
            }
            Step::Leave(why) => {
                self.box_left(st, p, key, why).await;
                Ok(false)
            }
        }
    }

    /// The box into a page that has none: in place of the result marker, else above the
    /// page's topics, else at its end.
    async fn insert_box(&self, doc: &Doc, text: &str) -> Result<()> {
        let marker = page::RESULT_MARKER;
        if doc.text.contains(marker)
            && (self.wiki)
                .patch(&doc.id, marker, &format!("\n\n{text}\n\n"))
                .await?
        {
            return Ok(());
        }
        if let Some(line) = page::topics_heading_line(&doc.text) {
            if doc.text.matches(line.as_str()).count() == 1
                && (self.wiki)
                    .patch(&doc.id, &line, &format!("{text}\n\n{line}"))
                    .await?
            {
                return Ok(());
            }
        }
        self.wiki.append(&doc.id, &format!("\n\n{text}")).await
    }

    /// The bot leaves a page's result box alone from now on: in the log and, once, to the
    /// admins (the page shows something else than its minutes give, and nobody in the room
    /// is told).
    async fn box_left(&self, st: &State, p: &Plenum, key: &str, why: BoxLeft) {
        let Some(m) = st.plenums.get(&p.key).and_then(|ps| ps.meetings.get(key)) else {
            return;
        };
        let what = match why {
            BoxLeft::Changed => "someone changed it",
            BoxLeft::Removed => "someone took it off the page",
            BoxLeft::Theirs => "the page has one I did not write",
            BoxLeft::Several => "the page has more than one, or its text twice",
            BoxLeft::Lost => "what I wrote was not on the page afterwards, three times",
        };
        warn!(plenum = %p.key, meeting = %key, why = ?why, "The result box of the page is left alone from now on");
        if why == BoxLeft::Theirs {
            // never the bot's: nothing of the bot's is lost, and nothing to tell
            return;
        }
        let note = format!(
            "📋 **{}**: I keep the box \"{}\" on {} up to date no longer: {what}. What is \
             there stays as it is; when the minutes change, the box has to be changed by hand.",
            crate::minutes::literal(&p.name),
            page::BOX_TITLE,
            self.link_of(m),
        );
        let told = self
            .chat
            .tell_admins(&note, &format!("plenum-box-left-{}", m.doc_id))
            .await;
        if let Err(e) = told {
            warn!(plenum = %p.key, meeting = %key, "Telling the admins about the result box: {e:#}");
        }
    }

    /// The result box of a closed meeting's page after its minutes changed (its chat
    /// minutes filed, edited or withdrawn after the close, the page itself followed):
    /// what the page shows at the top is what its minutes say.
    pub(super) async fn box_follows(
        &self,
        st: &mut State,
        p: &Plenum,
        key: &str,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let Some(m) = (st.plenums.get(&p.key))
            .and_then(|ps| ps.meetings.get(key))
            .filter(|m| m.created && m.close.done)
        else {
            return Ok(());
        };
        let Some(doc) = self.wiki.doc(&m.doc_id).await? else {
            return Ok(());
        };
        self.sync_box(st, p, key, &doc, now, BoxCheck::Changed)
            .await?;
        Ok(())
    }

    /// The chat minutes as a document, as they read now: with the changes people made to
    /// their section on this page; None when their text is the page's own (read with it).
    fn chat_record(
        &self,
        p: &Plenum,
        f: &crate::state::Filing,
        doc: &Doc,
    ) -> Option<crate::record::Record> {
        let ours = f.created && !f.away && f.page.as_deref() == Some(doc.id.as_str());
        match page::chat_section(&doc.text) {
            Some(s) if ours && (f.ahead || f.adopted) => {
                Some(self.section_reading(p, f, &doc.text[s.body]).1)
            }
            None if ours => None,
            _ => {
                let texts: Vec<&str> = f.active().map(|t| t.text.as_str()).collect();
                Some(crate::minutes::record(&texts.join("\n\n")))
            }
        }
    }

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
    pub(super) async fn tasks_onto_next_page(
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
}
