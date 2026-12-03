//! The close of a meeting's minutes: the result box onto the page, the decisions into the
//! decision list, the summary (or the minutes) into the room, the open tasks onto the next
//! page.

use super::*;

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
        // what the box shows at a glance besides: the page's marked lines, the chat minutes'
        let mut glance = page::Glance::of(&crate::record::parse(
            &page::without_box(&doc.text),
            crate::record::Source::Wiki,
        ));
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
            if let Some(r) = self.chat_record(p, f, &doc) {
                glance = glance.and(page::Glance::of(&r));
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
        // the result box at the page's top, before anything else; written, then seen at a later tick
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
                let chat_box = chat.as_ref().map(|f| page::ChatBox {
                    postponed: &f.read.postponed,
                });
                let text = page::result_box_full(
                    &outcome.decisions,
                    &topics,
                    &outcome.tasks,
                    chat_box.as_ref(),
                    &glance,
                );
                meeting(st, p, key).close.box_written = Some(crate::merge::stamp(&text));
                self.save(st).await?;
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

        // 3. the summary
        let m = meeting(st, p, key);
        if !m.close.summary.done {
            let txn = m.close.summary.txn();
            self.save(st).await?;
            if !sends(p.messages, Notice::Summary) {
                // quiet: nothing after the meeting
            } else if chat.is_some() {
                // the minutes are in the room already
            } else if shared == Publication::Full {
                // 2. `full`: the minutes written on the page go into the room as one message
                // (CHAT-MINUTES.md §8); too long a message: the summary with the link
                let place = (start, link.as_str(), decisions_link.as_deref());
                let (raw, summary) = self.room_text(st, p, place, &topics, &outcome);
                // who a task or a decision mentions in the wiki is mentioned in the chat too
                let (text, users) = protocol::for_matrix(&raw, |name| self.account_of(name));
                let event = self
                    .chat
                    .send_mentioning(&p.room, &text, &users, Notice::Summary, &txn)
                    .await
                    .context(ROOM)?;
                let c = &mut meeting(st, p, key).close;
                c.published = Some(event.clone());
                c.published_at = Some(now);
                c.published_summary = summary;
                c.published_text = Some(crate::minutes::exact(&raw));
                if !summary {
                    st.minutes
                        .plenums
                        .entry(p.key.clone())
                        .or_default()
                        .wiki_message = Some(crate::state::WikiMessage {
                        day: start.date(),
                        event,
                    });
                }
            } else {
                let text = protocol::closed_note(p, start, &link, shared);
                self.chat
                    .send(&p.room, &text, Notice::Summary, &txn)
                    .await
                    .context(ROOM)?;
            }
            meeting(st, p, key).close.summary.done = true;
            self.save(st).await?;
        }
        self.note_publication(st, p, key, &doc_id).await?;
        if let Some(f) = &chat {
            self.closed_with_chat(st, p, key, f, &link).await?;
        } else {
            self.shorten_template(st, p, key, false)
                .await
                .context(ROOM)?;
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
        if c.published.is_some() && !c.published_summary {
            self.save(st).await?;
            self.sync_pin(st, p).await;
        }
        info!(plenum = %p.key, meeting = %key, decisions = outcome.decisions.len(), publication = shared.word(), "Protocol closed");
        self.save(st).await?;
        Ok(())
    }

    /// What the room has of a meeting's page shared in full: the minutes as one message
    /// (CHAT-MINUTES.md §8), or the summary (true) when minutes are not taken from the chat
    /// or the message would be too long. Without the tasks withheld from the chat.
    /// `place`: the meeting, the page's link, the decision list's link.
    pub(super) fn room_text(
        &self,
        st: &State,
        p: &Plenum,
        place: (MeetingKey, &str, Option<&str>),
        topics: &[page::Topic],
        outcome: &protocol::Outcome,
    ) -> (String, bool) {
        let (start, link, decisions_link) = place;
        let none = Vec::new();
        let withheld = (st.plenums.get(&p.key)).map_or(&none, |ps| &ps.withheld_tasks);
        let shown = protocol::Outcome {
            decisions: outcome.decisions.clone(),
            tasks: (outcome.tasks.iter())
                .filter(|t| protocol::may_share_task(t, withheld))
                .cloned()
                .collect(),
        };
        let minutes = (self.minutes.from_chat)
            .then(|| protocol::minutes_message(p, start, link, topics, &shown, withheld))
            .flatten();
        match minutes {
            Some(text) => (text, false),
            None => (
                protocol::summary(p, start, link, &shown, decisions_link),
                true,
            ),
        }
    }

    /// The result box of a closed meeting's page written anew when its chat minutes say
    /// something else now (filed, edited or withdrawn after the close, their section changed
    /// in the wiki): what the page shows at a glance is what its minutes say. Only a box that
    /// still reads as the bot wrote it; one people changed, or took away, is theirs. The write
    /// replaces exactly the box as just read.
    pub(super) async fn refresh_box(&self, st: &mut State, p: &Plenum, key: &str) -> Result<()> {
        let Some(m) = (st.plenums.get(&p.key))
            .and_then(|ps| ps.meetings.get(key))
            .filter(|m| m.created && m.close.done)
        else {
            return Ok(());
        };
        let (Some(written), Some(start)) = (m.close.box_written, m.start) else {
            return Ok(());
        };
        let doc_id = m.doc_id.clone();
        let Some(doc) = self.wiki.doc(&doc_id).await?.filter(|d| !d.archived) else {
            return Ok(());
        };
        let Some(range) = page::box_range(&doc.text) else {
            return Ok(());
        };
        let current = &doc.text[range];
        if crate::merge::stamp(current) != written {
            return Ok(());
        }
        let chat = self.chat_minutes_of(st, p, key);
        let mut outcome = protocol::extract(&doc.text);
        let mut glance = page::Glance::of(&crate::record::parse(
            &page::without_box(&doc.text),
            crate::record::Source::Wiki,
        ));
        if let Some(r) = chat.as_ref().and_then(|f| self.chat_record(p, f, &doc)) {
            glance = glance.and(page::Glance::of(&r));
        }
        if self.minutes.from_chat {
            self.merge_chat(st, p, &mut outcome, chat.as_ref(), start);
        }
        let chat_box = chat.as_ref().map(|f| page::ChatBox {
            postponed: &f.read.postponed,
        });
        let text = page::result_box_full(
            &outcome.decisions,
            &page::topics(&doc.text),
            &outcome.tasks,
            chat_box.as_ref(),
            &glance,
        );
        let stamp = crate::merge::stamp(&text);
        if stamp == written {
            return Ok(());
        }
        if !self.wiki.patch(&doc_id, current, &text).await? {
            // someone is changing the page right now: the next change of the minutes tries again
            warn!(plenum = %p.key, meeting = %key, "The result box changed while it was written anew; left as it is");
            return Ok(());
        }
        info!(plenum = %p.key, meeting = %key, "Result box written anew: the chat minutes say something else now");
        meeting(st, p, key).close.box_written = Some(stamp);
        self.save(st).await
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

    /// The page says, discreetly, that its minutes (or their summary) went into the room: when
    /// they were sent (local time) and a link to the message. Only once they were sent; it
    /// gives the time and never says the message is current (`follow.rs` adds when the message
    /// was last edited to follow the page).
    /// Once: a page that has the message's link already (a crash after the write) gets no
    /// second notice.
    async fn note_publication(
        &self,
        st: &mut State,
        p: &Plenum,
        key: &str,
        doc_id: &str,
    ) -> Result<()> {
        let c = &meeting(st, p, key).close;
        let (Some(event), Some(at), false) =
            (c.published.clone(), c.published_at, c.published_noted)
        else {
            return Ok(());
        };
        let summary = c.published_summary;
        let sender = self.me.as_ref().map(|m| m.to_string()).unwrap_or_default();
        let link = crate::minutes::matrix_link(p.room.as_str(), &event, &sender);
        let Some(doc) = self.wiki.doc(doc_id).await? else {
            meeting(st, p, key).close.published_noted = true;
            return self.save(st).await;
        };
        // (the link's event: Outline may write its `$` otherwise)
        if !doc.text.contains(event.trim_start_matches('$')) && !doc.archived {
            let note = protocol::publication_note(at.with_timezone(&self.tz), &link, summary, None);
            let placed = match page::topics_heading_line(&doc.text) {
                Some(line) => {
                    self.wiki
                        .patch(doc_id, &line, &format!("{note}\n\n{line}"))
                        .await?
                }
                None => false,
            };
            if !placed {
                self.wiki.append(doc_id, &format!("\n\n{note}")).await?;
            }
        }
        meeting(st, p, key).close.published_noted = true;
        self.save(st).await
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
