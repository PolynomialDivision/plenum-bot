//! A closed meeting's page stays its minutes (PLENUM-PAGES.md §15): for a while after the
//! close the page is read again, and when it says something else, the plenum's lists and the
//! result box follow it. Nothing of it goes into the room: what changed is in the wiki.
//!
//! Nothing tells the bot about a change in the wiki, so the page is read on a schedule:
//! every [`PAGE_CHECK_EVERY`] for [`PAGE_WATCH`] after its meeting, and once a day after
//! that for as long as the bot knows the meeting (the last 60 of a plenum: `state.rs`), a
//! few pages a tick. No page is searched for and no history is read: one read of a page the
//! bot made. What is compared is not the page's text but what it gives (its decisions, its
//! open tasks, its topics): the bot's own writes to the page (the box, the notices, the chat
//! section) change none of these, so they never make it follow again. A change is followed
//! once the page has said the same for [`chat_flow::QUIET`]: people save while they are
//! still writing.

use super::*;
use crate::state::{Followed, Read};

/// How often a closed meeting's page is read while it is watched closely.
const PAGE_CHECK_EVERY: Duration = Duration::minutes(15);

/// For how long after its meeting (or the last change followed) a page is watched closely.
const PAGE_WATCH: Duration = Duration::days(30);

/// How often an older page is read.
const OLD_PAGE_CHECK_EVERY: Duration = Duration::days(1);

/// Of the older pages at most this many are read at a tick, the longest unread first: after
/// a start (or the update that began to read them) they come due together.
const OLD_PAGES_A_TICK: usize = 2;

/// Whether a change of the page is under way: seen and not followed yet, or written by the
/// bot and not seen on the page yet. Such a page is read as often as a recent one.
/// (`boxed`: the plenum has a result box; without one nothing of it is under way.)
fn settling(m: &Meeting, boxed: bool) -> bool {
    let lists = m.close.page.as_ref().is_some_and(|f| f.differs.is_some());
    let result =
        (m.close.decisions_box.as_ref()).is_some_and(|b| b.wanted.is_some() || b.writing.is_some());
    lists || (boxed && result)
}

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
        let mut due: Vec<String> = Vec::new();
        let mut old: Vec<(Option<DateTime<Utc>>, String)> = Vec::new();
        let closed = (st.plenums.get(&p.key).into_iter())
            .flat_map(|ps| ps.meetings.iter())
            .filter(|(_, m)| m.created && m.close.done && !m.cancelled && !m.skipped);
        for (key, m) in closed {
            let Some(start) = m.start else { continue };
            let unread = |every| (m.close.page_checked_at).is_none_or(|at| now - at >= every);
            let followed = m.close.page.as_ref().and_then(|f| f.followed_at);
            let last =
                (followed.map(|at| at.date_naive())).map_or(start.date(), |d| d.max(start.date()));
            if today - last < PAGE_WATCH || settling(m, p.decision_summary) {
                if unread(PAGE_CHECK_EVERY) {
                    due.push(key.clone());
                }
            } else if unread(OLD_PAGE_CHECK_EVERY) {
                old.push((m.close.page_checked_at, key.clone()));
            }
        }
        old.sort();
        due.extend(old.into_iter().take(OLD_PAGES_A_TICK).map(|(_, key)| key));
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
        // deleted or archived: nothing to follow (looked at again, it may come back)
        let Some(doc) = self.wiki.doc(&m.doc_id).await?.filter(|d| !d.archived) else {
            return Ok(());
        };
        if self.lists_follow_page(st, p, key, &m, &doc, now).await? {
            return Ok(());
        }
        // the result box by itself: it shows more of a decision than the lists keep (the
        // lines that belong to it), and a write of the bot is seen on the page here
        self.sync_box(st, p, key, &doc, now, BoxCheck::Page).await?;
        Ok(())
    }

    /// The plenum's lists and the result box follow the page when what it gives has changed
    /// and settled. Whether they did: false while nothing changed or a change is still new.
    async fn lists_follow_page(
        &self,
        st: &mut State,
        p: &Plenum,
        key: &str,
        m: &Meeting,
        doc: &Doc,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        let Some(start) = m.start else {
            return Ok(false);
        };
        let link = self.link_of(m);
        let shared = publication(p, m);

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
        // what the page gives, and only the page: its decisions, its open tasks and its
        // topics. Not what the bot would write from them now: that changes with the settings
        // and with a new version of the bot, and neither is a change of the page.
        let says = crate::minutes::exact(&format!(
            "{:?}\n{:?}\n{:?}",
            own.decisions, own.tasks, topics
        ));

        let Some(base) = m.close.page.clone() else {
            // closed by a version that did not follow pages (or without its page, which was
            // gone then): what the lists have is not known, so following starts from the page
            // as it reads now. Such a version did not keep the box it wrote (`box_written`):
            // it is not touched.
            let c = &mut meeting(st, p, key).close;
            c.page = Some(Followed {
                decisions: own.decisions,
                tasks: own.tasks,
                applied: Some(says),
                ..Default::default()
            });
            self.save(st).await?;
            return Ok(false);
        };
        if base.applied == Some(says) {
            if base.differs.is_some() {
                // changed and changed back
                let f = meeting(st, p, key).close.page.as_mut().expect("read above");
                f.differs = None;
                self.save(st).await?;
            }
            return Ok(false);
        }
        let since = match base.differs {
            Some((s, at)) if s == says => at,
            _ => {
                let f = meeting(st, p, key).close.page.as_mut().expect("read above");
                f.differs = Some((says, now));
                self.save(st).await?;
                return Ok(false);
            }
        };
        if now - since < chat_flow::QUIET {
            return Ok(false);
        }

        // 1. the decision list: a block when the page's decisions changed
        let decisions_changed = own.decisions != base.decisions;
        if decisions_changed {
            let list = self.setup(st, p).await?.2;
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
        self.sync_box(st, p, key, doc, now, BoxCheck::Changed)
            .await?;

        let f = meeting(st, p, key).close.page.as_mut().expect("read above");
        f.applied = Some(says);
        f.differs = None;
        self.save(st).await?;
        Ok(true)
    }
}
