//! Every plenum's area in the wiki: the collection with its access, the template, the
//! decision list, the rules, the protocols document, the overview and the pins.

use super::*;

impl<W: Wiki, C: Chat> Engine<W, C> {
    /// The area in the wiki: checked every [`AREA_EVERY`] (and right after the start), the
    /// overview written when its text changed.
    pub(super) async fn tick_area(
        &self,
        st: &mut State,
        p: &Plenum,
        now: DateTime<Utc>,
    ) -> Result<()> {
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

    /// The plenum's area, found or created again (also when someone deleted a part): the
    /// collection with its access and group, the template, the decision list, the rules, the
    /// protocols document and the overview. `(collection, template text, decisions doc)`.
    pub(super) async fn setup(&self, st: &mut State, p: &Plenum) -> Result<(String, String, Doc)> {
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
                    &former::chat_templates(),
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
}
