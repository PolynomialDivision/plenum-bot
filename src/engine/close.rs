//! The close of a meeting's minutes: the decisions into the decision list, the PDF in
//! the wiki and in the room, the summary, the open tasks onto the next page.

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
}
