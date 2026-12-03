//! A closed meeting's page stays its minutes (PLENUM-PAGES.md §15): for a while after the
//! close the page is read again, and when it says something else, the plenum's lists, the
//! result box and the bot's own message in the room follow it.
//!
//! Nothing tells the bot about a change in the wiki, so the page is read on a schedule. What
//! is compared is not the page's text but what it gives (its decisions, its open tasks, its
//! topics, which the room's message and the box are written from): the bot's own writes to
//! the page (the box, the notices, the chat section) change none of these, so they never make
//! it follow again; and neither the settings, nor tasks later meetings keep from the chat, nor
//! a new version of the bot that writes the message otherwise edit a message of a page nobody
//! changed. A change is followed once the page has said the same for [`chat_flow::QUIET`]:
//! people save while they are still writing.

use super::*;
use crate::state::{Followed, Read};

/// How often a closed meeting's page is read.
const PAGE_CHECK_EVERY: Duration = Duration::minutes(15);

/// For how long after its meeting (or the last change followed) a page is read.
const PAGE_WATCH: Duration = Duration::days(30);

impl<W: Wiki, C: Chat> Engine<W, C> {
    /// The closed pages that are due: each read once and followed when it changed. The first
    /// error is given back; the other pages are still looked at.
    pub(super) async fn follow_pages(
        &self,
        st: &mut State,
        p: &Plenum,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let today = now.date_naive();
        let due: Vec<String> = (st.plenums.get(&p.key))
            .map(|ps| {
                (ps.meetings.iter())
                    .filter(|(_, m)| m.created && m.close.done && !m.cancelled && !m.skipped)
                    .filter(|(_, m)| {
                        (m.close.page_checked_at).is_none_or(|at| now - at >= PAGE_CHECK_EVERY)
                    })
                    .filter(|(_, m)| {
                        let Some(start) = m.start else { return false };
                        let followed = m.close.page.as_ref().and_then(|f| f.followed_at);
                        let last = (followed.map(|at| at.date_naive()))
                            .map_or(start.date(), |d| d.max(start.date()));
                        today - last < PAGE_WATCH
                    })
                    .map(|(k, _)| k.clone())
                    .collect()
            })
            .unwrap_or_default();
        let mut first = None;
        for key in due {
            if let Err(e) = self.follow_page(st, p, &key, now).await {
                warn!(plenum = %p.key, meeting = %key, "Following the closed page (again at its next check): {e:#}");
                first.get_or_insert(e);
            }
        }
        first.map_or(Ok(()), Err)
    }

    /// One closed page, read now. Every step is safe to repeat: after a failure or a restart
    /// the next check does what is left.
    async fn follow_page(
        &self,
        st: &mut State,
        p: &Plenum,
        key: &str,
        now: DateTime<Utc>,
    ) -> Result<()> {
        meeting(st, p, key).close.page_checked_at = Some(now);
        let m = meeting(st, p, key).clone();
        let Some(start) = m.start else {
            return Ok(());
        };
        // deleted or archived: nothing to follow (looked at again, it may come back)
        let Some(doc) = self.wiki.doc(&m.doc_id).await?.filter(|d| !d.archived) else {
            return Ok(());
        };
        let link = self.link_of(&m);
        let shared = publication(p, &m);
        self.note_update(st, p, key, &doc).await?;

        // what the page itself says (its chat minutes are followed by `chat_flow`)
        let read = protocol::extract(&doc.text);
        let topics = page::topics(&doc.text);
        let hidden = m.close.page.as_ref().map_or(&[][..], |f| &f.hidden[..]);
        let own = protocol::Outcome {
            decisions: read.decisions,
            tasks: (read.tasks.into_iter())
                .filter(|t| !hidden.contains(t))
                .collect(),
        };
        // the room has a message of the page that the bot may edit
        let in_room = m.close.published.is_some()
            && shared == Publication::Full
            && sends(p.messages, Notice::Summary);
        let draft = in_room.then(|| self.room_text(st, p, (start, &link, None), &topics, &own));
        // what the page gives, and only the page: its decisions, its open tasks and its
        // topics (what the room's message and the box are written from). Not the message as
        // the bot would write it now: that changes with the settings, with tasks later
        // meetings keep from the chat and with a new version of the bot, and the room's
        // message of a page nobody changed is not edited for any of them.
        let says = crate::minutes::exact(&format!(
            "{:?}\n{:?}\n{:?}",
            own.decisions, own.tasks, topics
        ));

        let summary = draft.as_ref().is_some_and(|(_, summary)| *summary);
        let Some(base) = m.close.page.clone() else {
            // closed by a version that did not follow pages (or without its page, which was
            // gone then): what the lists have is not known, so following starts from the page
            // as it reads now. Such a version kept no message the bot could edit
            // (`published`), nor the box it wrote (`box_written`): neither is touched.
            let c = &mut meeting(st, p, key).close;
            c.page = Some(Followed {
                decisions: own.decisions,
                tasks: own.tasks,
                applied: Some(says),
                ..Default::default()
            });
            return self.save(st).await;
        };
        if base.applied == Some(says) {
            if base.differs.is_some() {
                // changed and changed back
                let f = meeting(st, p, key).close.page.as_mut().expect("read above");
                f.differs = None;
                self.save(st).await?;
            }
            return Ok(());
        }
        let since = match base.differs {
            Some((s, at)) if s == says => at,
            _ => {
                let f = meeting(st, p, key).close.page.as_mut().expect("read above");
                f.differs = Some((says, now));
                return self.save(st).await;
            }
        };
        if now - since < chat_flow::QUIET {
            return Ok(());
        }

        // 1. the decision list: a block when the page's decisions changed
        let decisions_changed = own.decisions != base.decisions;
        let list = if decisions_changed || (summary && !own.decisions.is_empty()) {
            Some(self.setup(st, p).await?.2)
        } else {
            None
        };
        if let (true, Some(list)) = (decisions_changed, &list) {
            let title = m.title.clone().unwrap_or_else(|| protocol::title(p, start));
            // the time the page was first seen as it reads now: the same at a second try, so
            // a block appended before a failure is found again; "page" where the meeting has
            // chat minutes too, whose own blocks say "updated"
            let local = since.with_timezone(&self.tz);
            let at = format!(
                "{}, {}",
                schedule::describe_day(local.date_naive()),
                local.format("%H:%M")
            );
            let word = match self.chat_minutes_of(st, p, key) {
                Some(_) => "page updated",
                None => "updated",
            };
            let heading = format!(
                "### [{}]({link}) ({word} {at})",
                crate::minutes::literal(&title)
            );
            let mut block = format!("{heading}\n\n");
            if own.decisions.is_empty() {
                block.push_str("No decisions any more.\n");
            }
            for d in &own.decisions {
                let d = d.replace('[', "\\[").replace(']', "\\]");
                block.push_str(&format!("* {d}\n"));
            }
            if !list.text.contains(&heading[4..]) {
                self.wiki.append(&list.id, &format!("\n\n{block}")).await?;
            }
        }

        // 2. the plenum's lists
        if decisions_changed || own.tasks != base.tasks {
            let as_read = |decisions: &[String], tasks: &[String]| Read {
                decisions: decisions.to_vec(),
                tasks: tasks.to_vec(),
                ..Default::default()
            };
            // not open on the page any more (ticked there, or taken out): closed for the
            // pages that carry it on, as at a close
            let resolved: Vec<String> = (base.tasks.iter())
                .filter(|t| !(own.tasks.iter()).any(|o| crate::minutes::same_task(o, t)))
                .cloned()
                .collect();
            let place = chat_flow::Place {
                day: start.date(),
                from: start,
                link: &link,
                shared,
            };
            let (old, new) = (
                as_read(&base.decisions, &base.tasks),
                as_read(&own.decisions, &own.tasks),
            );
            self.lists_follow(st, p, &old, &new, &resolved, &place)
                .await?;
            // the overview's decisions of this page are what the page and its chat minutes
            // say now, as a close sets them: one the lists had from a version of the page the
            // bot never compared (a page closed by a version before) does not stay beside it
            let chat = (self.chat_minutes_of(st, p, key))
                .and_then(|f| f.applied)
                .map_or_else(Vec::new, |a| a.decisions);
            let date = start.date();
            let ps = st.plenums.entry(p.key.clone()).or_default();
            ps.decisions.retain(|d| d.link != link);
            let all =
                (own.decisions.iter()).chain(chat.iter().filter(|d| !own.decisions.contains(d)));
            ps.decisions.extend(all.map(|text| crate::state::Carried {
                text: text.clone(),
                date,
                link: link.clone(),
            }));
            ps.decisions.sort_by_key(|d| d.date);
            let f = meeting(st, p, key).close.page.as_mut().expect("read above");
            f.decisions = own.decisions.clone();
            f.tasks = own.tasks.clone();
            f.followed_at = Some(now);
            self.save(st).await?;
            info!(plenum = %p.key, meeting = %key, "The plenum's lists follow the closed page");
        }

        // 3. the result box (only one that still reads as the bot wrote it)
        self.refresh_box(st, p, key).await?;

        // 4. the bot's message in the room: edited, which pings nobody
        if in_room {
            let decisions_link = (list.as_ref())
                .filter(|_| !own.decisions.is_empty())
                .map(|d| self.wiki.link(&d.url));
            let place = (start, link.as_str(), decisions_link.as_deref());
            let (raw, summary) = self.room_text(st, p, place, &topics, &own);
            let stamp = crate::minutes::exact(&raw);
            let c = &mut meeting(st, p, key).close;
            match (c.published.clone(), c.published_text) {
                // (what the room has is not known: taken as what the page says now)
                (Some(_), None) => c.published_text = Some(stamp),
                (Some(event), Some(has)) if has != stamp => {
                    let (text, _) = protocol::for_matrix(&raw, |name| self.account_of(name));
                    // one transaction per change of the page: the same at a second try
                    let txn = format!(
                        "plenum-follow-{}-{}",
                        event.trim_start_matches('$'),
                        since.timestamp()
                    );
                    self.chat
                        .edit(&p.room, &event, &text, &txn)
                        .await
                        .context(ROOM)?;
                    let c = &mut meeting(st, p, key).close;
                    c.published_text = Some(stamp);
                    c.published_summary = summary;
                    c.published_updated = Some(now);
                    let f = c.page.as_mut().expect("read above");
                    f.followed_at = Some(now);
                    info!(plenum = %p.key, meeting = %key, "The minutes' message in the room follows the closed page");
                }
                _ => {}
            }
            self.save(st).await?;
            // the pin is for minutes in full: a message that became the summary (the page
            // grew too long) gives it up, one that became the minutes takes it unless a
            // later meeting's has it
            let c = &meeting(st, p, key).close;
            if let Some(event) = c.published.clone() {
                let summary = c.published_summary;
                let pm = st.minutes.plenums.entry(p.key.clone()).or_default();
                let has = pm.wiki_message.as_ref().is_some_and(|w| w.event == event);
                let later = (pm.wiki_message.as_ref()).is_some_and(|w| w.day > start.date());
                if summary && has {
                    pm.wiki_message = None;
                } else if !summary && !has && !later {
                    pm.wiki_message = Some(crate::state::WikiMessage {
                        day: start.date(),
                        event,
                    });
                }
                if has == summary && !(later && !summary) {
                    self.save(st).await?;
                    self.sync_pin(st, p).await;
                }
            }
        }

        let f = meeting(st, p, key).close.page.as_mut().expect("read above");
        f.applied = Some(says);
        f.differs = None;
        self.save(st).await?;
        // 5. the page's note says when the message was edited (the page as read above: the
        // note's line is the same in it)
        self.note_update(st, p, key, &doc).await
    }

    /// The page's note that its minutes went into the room also says when the message was
    /// last edited to follow the page. It replaces exactly the note's line as just read; a
    /// note people took off the page is not put back.
    async fn note_update(&self, st: &mut State, p: &Plenum, key: &str, doc: &Doc) -> Result<()> {
        let c = &meeting(st, p, key).close;
        let (Some(event), Some(at), Some(updated)) =
            (c.published.clone(), c.published_at, c.published_updated)
        else {
            return Ok(());
        };
        if c.published_updated_noted == Some(updated) {
            return Ok(());
        }
        let summary = c.published_summary;
        // (the link's event: Outline may write its `$` otherwise)
        let id = event.trim_start_matches('$');
        let line =
            (doc.text.lines()).find(|l| l.contains(protocol::PUBLICATION_MARK) && l.contains(id));
        if let Some(line) = line {
            let sender = self.me.as_ref().map(|m| m.to_string()).unwrap_or_default();
            let link = crate::minutes::matrix_link(p.room.as_str(), &event, &sender);
            let note = protocol::publication_note(
                at.with_timezone(&self.tz),
                &link,
                summary,
                Some(updated.with_timezone(&self.tz)),
            );
            let want = note.lines().nth(1).unwrap_or_default();
            if !self.wiki.patch(&doc.id, line, want).await? {
                // someone is changing the page right now: tried again at its next check
                tracing::debug!(plenum = %p.key, meeting = %key, "The page's note of the message changed while it was written");
                return Ok(());
            }
        }
        meeting(st, p, key).close.published_updated_noted = Some(updated);
        self.save(st).await
    }
}
