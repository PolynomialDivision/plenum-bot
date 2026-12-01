//! A plenum's own settings in its room (plenum_settings.rs): the plenum as they make it,
//! which plenum a settings command is for, `!plenum settings` and `!plenum set`/`reset`.

use super::*;

impl<W: Wiki, C: Chat> Engine<W, C> {
    /// The plenum with its room's own settings applied (plenum_settings.rs).
    pub(crate) fn effective(&self, st: &State, base: &Plenum) -> Plenum {
        match st.settings.plenums.get(&base.key) {
            Some(room) => plenum_settings::apply(base, &room.values),
            None => base.clone(),
        }
    }

    /// The plenum a settings command is for: in its room by the key or alone, in an admin's
    /// direct chat by its key.
    pub(super) fn pick_for_settings<'a>(
        &'a self,
        room: &RoomId,
        key: Option<&str>,
        scope: Scope,
    ) -> Result<&'a Plenum, String> {
        if scope == Scope::AdminDm && self.plenums_in(room).is_empty() {
            return match key {
                Some(k) => self
                    .plenums
                    .iter()
                    .find(|p| p.key == k)
                    .ok_or_else(|| format!("There is no plenum “{k}”.")),
                None => Err("Which plenum? Add its key: `!plenum settings house`.".to_owned()),
            };
        }
        self.pick(room, key)
    }

    fn key_hint(&self, p: &Plenum, room: &RoomId) -> String {
        if self.plenums_in(room).len() == 1 && p.room == room {
            String::new()
        } else {
            format!("{} ", p.key)
        }
    }

    /// `!plenum settings`.
    pub(super) fn settings_text(
        &self,
        st: &State,
        p: &Plenum,
        user: &UserId,
        room: &RoomId,
    ) -> String {
        let empty = plenum_settings::RoomSettings::default();
        let own = st.settings.plenums.get(&p.key).unwrap_or(&empty);
        plenum_settings::describe(p, own, self.may_organize(p, user), &self.key_hint(p, room))
    }

    /// `!plenum set <name> <value>` (`value` None: reset). The answer says what changed; a
    /// change from somewhere else is said in the plenum's room too (with `messages all`).
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn change_setting(
        &self,
        st: &mut State,
        p: &Plenum,
        sender: &Sender,
        room: &RoomId,
        name: &str,
        value: Option<&str>,
        now: DateTime<Utc>,
    ) -> String {
        if !plenum_settings::is_setting(name) {
            return plenum_settings::normalize(name, "").unwrap_err();
        }
        if !self.may_organize(p, &sender.id) {
            return "⛔ Only the plenum's organizers (or a bot admin) may change its settings."
                .to_owned();
        }
        if let Some(why) = plenum_settings::refused(p) {
            return why;
        }
        let value = match value {
            Some(raw) => match plenum_settings::normalize(name, raw) {
                Ok(v) => Some(v),
                Err(why) => return why,
            },
            None => None,
        };
        let admin = self.admins.contains(&sender.id);
        let own = st.settings.plenums.entry(p.key.clone()).or_default();
        if !own.may_change(sender.id.as_str(), admin, now) {
            return format!(
                "⏳ That is enough changes for today ({} per person, {} per plenum); more tomorrow, please.",
                plenum_settings::PER_PERSON_A_DAY,
                plenum_settings::PER_PLENUM_A_DAY
            );
        }
        let before_values = own.values.clone();
        let before = plenum_settings::current(p, &own.values, name);
        match &value {
            Some(v) => {
                own.values.insert(name.to_owned(), v.clone());
            }
            None => {
                own.values.remove(name);
            }
        }
        let after = plenum_settings::current(p, &own.values, name);
        if before == after {
            own.values = before_values;
            return format!("`{name}` is **{after}** already.");
        }
        own.changes.push(plenum_settings::Change {
            by: sender.name.clone(),
            by_user: sender.id.to_string(),
            name: name.to_owned(),
            from: before.clone(),
            to: after.clone(),
            at: now,
        });
        if let Err(e) = self.save(st).await {
            error!("{e:#}");
            // undone: what is not saved must not seem changed
            let own = st.settings.plenums.entry(p.key.clone()).or_default();
            own.changes.pop();
            own.values = before_values;
            // settings.json may have been written before state.json failed
            if let Err(e) = self.save(st).await {
                error!("Undoing a setting that could not be saved: {e:#}");
            }
            return "⚠️ The setting could not be saved just now. Please try again.".to_owned();
        }
        info!(plenum = %p.key, setting = name, from = %before, to = %after, "Setting changed");
        let said = format!(
            "{}{}. `!plenum settings` shows them all.",
            plenum_settings::change_text(p, &sender.name, name, &before, &after),
            if value.is_none() {
                " (the default again)"
            } else {
                ""
            }
        );
        // changed elsewhere (an admin's direct chat): the room hears it, unless it is quiet
        // (before the change or after it)
        let now_p = self.effective(st, p);
        let was_p = plenum_settings::apply(p, &before_values);
        if room != p.room
            && sends(now_p.messages, Notice::Setting)
            && sends(was_p.messages, Notice::Setting)
        {
            let txn = format!("plenum-setting-{}", uuid::Uuid::new_v4());
            if let Err(e) = self.chat.send(&p.room, &said, Notice::Setting, &txn).await {
                warn!(plenum = %p.key, "Telling the room about a setting: {e:#}");
            }
        }
        said
    }
}
