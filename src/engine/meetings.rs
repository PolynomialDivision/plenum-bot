//! A meeting from the calendar to its page: the calendar followed (moves, cancellations),
//! each meeting's steps at the tick (prepare, announce, remind), the topics carried on,
//! and the meeting commands (`!top`, `!minutes`, the overview, who sees the minutes).

use super::*;

impl<W: Wiki, C: Chat> Engine<W, C> {
    /// The calendar as last read: an occurrence a meeting is known by keeps it, a moved one is renamed and
    /// announced again, one gone from the calendar before it began is cancelled, one that
    /// comes back is not any more.
    pub(super) async fn follow_calendar(&self, st: &mut State, p: &Plenum, now: DateTime<Utc>) {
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

    pub(super) async fn tick_plenum(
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
    pub(super) fn keep_topics(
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
    pub(super) async fn carry_topics_on(&self, st: &mut State, p: &Plenum) -> Result<()> {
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
    pub(super) fn days_after(&self, p: &Plenum, m: &Meeting, days: u32) -> DateTime<Utc> {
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
    /// agenda line on one of the old template. None: the page is gone; `Some(false)`: the item
    /// is on it already.
    async fn add_top_to(&self, doc_id: &str, top: &Top) -> Result<Option<bool>> {
        let Some(doc) = self.wiki.doc(doc_id).await? else {
            return Ok(None);
        };
        if !page::has_topics(&doc.text) {
            let line = protocol::top_line(top);
            let new = !protocol::contains_line(&doc.text, &line);
            return Ok(self.add_lines(doc_id, &[line]).await?.map(|()| new));
        }
        let block = page::topic_block(top);
        // after a restart the same item is not added twice (its heading and its author)
        let head: String = block.split("\n\n").take(2).collect::<Vec<_>>().join("\n\n");
        if protocol::contains_line(&doc.text, &head) {
            return Ok(Some(false));
        }
        self.add_block(&doc, &block).await?;
        Ok(Some(true))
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

    pub(super) fn link_of(&self, m: &Meeting) -> String {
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

    /// The next meeting that is not closed yet, from now on (one that runs counts).
    pub(super) fn next_meeting(
        &self,
        st: &mut State,
        p: &Plenum,
        now: DateTime<Utc>,
    ) -> Option<(String, MeetingKey)> {
        self.upcoming(st, p, now, 1).into_iter().next()
    }

    /// The meeting `!minutes done` means: the latest one that has started and is open.
    pub(super) fn current_meeting(
        &self,
        st: &State,
        p: &Plenum,
        now: DateTime<Utc>,
    ) -> Option<String> {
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
    pub(super) fn upcoming(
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

    pub(super) fn list(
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

    pub(super) async fn add_top(
        &self,
        st: &mut State,
        p: &Plenum,
        sender: &Sender,
        text: &str,
        now: DateTime<Utc>,
    ) -> String {
        self.add_topic(st, p, &sender.name, text, now).await.0
    }

    /// 📌 on a message in `room` ([`Engine::pin_topics`]): the message (`text`, by its author
    /// `by`) is a topic, as `!top` as a reply to it makes it, with the same answer. None when
    /// there is nothing to say: the topic is there already (a second 📌, a `!top` for the same
    /// message).
    pub async fn pin(
        &self,
        room: &RoomId,
        by: &str,
        text: &str,
        now: DateTime<Utc>,
    ) -> Option<String> {
        let mut st = self.state.lock().await;
        let answer = match self.pick(room, None) {
            Ok(p) => match self.add_topic(&mut st, p, by, text, now).await {
                (answer, true) => Some(answer),
                (_, false) => None,
            },
            Err(e) => Some(e),
        };
        self.save_or_log(&st).await;
        answer
    }

    /// A topic `text` by `by` onto the next page of `p` (`!top`, 📌): the answer, and whether
    /// it is worth saying (false: the topic was there already). The same topic (its text and
    /// author) is not added twice, neither while it waits for the page nor on the page.
    pub(super) async fn add_topic(
        &self,
        st: &mut State,
        p: &Plenum,
        by: &str,
        text: &str,
        now: DateTime<Utc>,
    ) -> (String, bool) {
        let top = Top {
            text: text.to_owned(),
            by: by.to_owned(),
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
            let pending = &mut st
                .plenums
                .get_mut(&p.key)
                .expect("next_meeting made it")
                .pending_tops;
            let new = !pending.iter().any(|t| t.text == top.text && t.by == top.by);
            if new {
                pending.push(top);
            }
            let answer = match self.next_meeting(st, p, now) {
                Some((_, start)) => format!(
                    "📝 Noted for {} on {}. The topic goes onto its page as soon as the page is open.",
                    p.name,
                    schedule::describe_meeting(start)
                ),
                None => format!("📝 Noted. {} has no meeting in the calendar yet; the topic goes onto the next page.", p.name),
            };
            return (answer, new);
        };
        match self.add_top_to(&doc_id, &top).await {
            Ok(Some(new)) => {
                if new {
                    info!(plenum = %p.key, meeting = %key, "Agenda item added");
                }
                let answer = match link {
                    Some(link) => format!("✅ On the page: {link}"),
                    None => "✅ On the page. The meeting is confidential: its page is in the \
                             wiki, not here."
                        .to_owned(),
                };
                (answer, new)
            }
            Ok(None) => (
                "⚠️ The minutes were deleted. Please ask the admins.".to_owned(),
                true,
            ),
            Err(e) => {
                warn!(plenum = %p.key, "Agenda item: {e:#}");
                ("⚠️ The item could not be added just now. Please write it into the minutes directly, or try again in a moment.".to_owned(), true)
            }
        }
    }

    pub(super) fn request_close(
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
    pub(super) async fn set_publication(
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
