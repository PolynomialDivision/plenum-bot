//! The rooms' members (`crate::membership`): who the bot serves, a round over the
//! managed rooms, the removals held for an admin (`!members`, `!members confirm`) and
//! the end of a stay.

use super::handovers::HandoverNews;
use super::*;

impl<W: Wiki, C: Chat> Engine<W, C> {
    /// The groups whose people the bot serves ([`config::managed_groups`]): the link codes and
    /// direct chats (main.rs `link_loop`) and the members' read (`members_loop`) use the same.
    pub fn managed_groups(&self) -> BTreeSet<String> {
        config::managed_groups(&self.plenums, &self.subtenant_groups)
    }

    /// Who lives here ([`config::living_groups`]): a stay of someone in none of them is over.
    fn living_groups(&self) -> BTreeSet<String> {
        config::living_groups(&self.plenums, &self.subtenant_groups)
    }

    /// Who the wiki's mentions are: every active person of a fresh read of the directory, by
    /// their shown name and by their login (a mention carries the name the wiki shows, which it
    /// takes from the house login), with their chosen account, else their house account
    /// ([`membership::address`]: a mention is no invitation, so an unchosen house account may
    /// be pinged). A name two people share names nobody.
    pub fn set_people(&self, people: &People) {
        let mut index: HashMap<String, Option<OwnedUserId>> = HashMap::new();
        for person in people.active() {
            let Some(account) = membership::address(people, person) else {
                continue;
            };
            let mut keys = vec![name_key(&person.username)];
            if !person.name.trim().is_empty() {
                keys.push(name_key(&person.name));
            }
            keys.dedup();
            for key in keys {
                index
                    .entry(key)
                    .and_modify(|known| {
                        if known.as_ref() != Some(&account) {
                            *known = None;
                        }
                    })
                    .or_insert_with(|| Some(account.clone()));
            }
        }
        *self.accounts_by_name.lock().unwrap() = index;
    }

    /// The account of the person the wiki shows as `name`, if exactly one.
    pub(super) fn account_of(&self, name: &str) -> Option<OwnedUserId> {
        self.accounts_by_name
            .lock()
            .unwrap()
            .get(&name_key(name))
            .cloned()
            .flatten()
    }

    /// [`Self::sync_members`] after a read of the directory: when it failed, every room stays
    /// as it is. Err: why nothing changed (the read, or a guard), for the loop's health.
    pub async fn sync_members_after(
        &self,
        read: Result<Snapshot>,
        now: DateTime<Utc>,
    ) -> Result<(), String> {
        match read {
            Ok(snapshot) => {
                let snapshot = Arc::new(snapshot);
                // who the wiki's @ mentions are, for the summaries in the chat
                self.set_people(&snapshot.people);
                *self.snapshot.lock().unwrap() = Some(Arc::clone(&snapshot));
                let synced = self.sync_members(&snapshot, now).await;
                // not when a guard stopped the round: the read is not to be acted on
                if synced.is_ok() && self.me.is_some() {
                    self.remind_stays(&snapshot.people, now).await;
                }
                synced
            }
            Err(e) => {
                warn!("Members: the directory could not be read ({e:#}); nothing changed");
                Err(format!("the directory could not be read: {e:#}"))
            }
        }
    }

    /// The rooms the members' sync manages, each with its plenums: every plenum in the room
    /// has a group (a room with a plenum without one, the house chat, is left alone) and none
    /// says `manage_room = false`.
    fn managed_rooms(&self) -> Vec<(OwnedRoomId, Vec<&Plenum>)> {
        let mut rooms: Vec<OwnedRoomId> = self.plenums.iter().map(|p| p.room.clone()).collect();
        rooms.sort();
        rooms.dedup();
        rooms
            .into_iter()
            .map(|room| {
                let here = self.plenums_in(&room);
                (room, here)
            })
            .filter(|(_, here)| here.iter().all(|p| p.group.is_some() && p.manage_room))
            .collect()
    }

    /// The plenums with a group whose room is not to be managed (`manage_room = false`), by
    /// name: nobody is invited to their rooms or removed from them.
    fn unmanaged_rooms(&self) -> Vec<&str> {
        self.plenums
            .iter()
            .filter(|p| p.group.is_some() && !p.manage_room)
            .map(|p| p.name.as_str())
            .collect()
    }

    /// The rooms of plenums with a group follow it (`crate::membership`): the chosen
    /// account of everyone in a plenum's group (and its `require_group`) is invited once and
    /// is the one that stays; their other accounts stay for the handover (`grace`, and after
    /// it while the chosen one is neither joined nor invited), all of them while they have not
    /// chosen; the accounts of nobody in it are removed, but for the
    /// kept accounts and the room's admins. A room shared by plenums follows all their
    /// groups. Nothing changes while the snapshot is stale or the house's group has nobody
    /// in it (Err: why), a room whose group the directory does not know is left as it is,
    /// and too many removals in one room wait for an admin (`!members confirm`).
    pub async fn sync_members(
        &self,
        snapshot: &Snapshot,
        now: DateTime<Utc>,
    ) -> Result<(), String> {
        let Some(me) = self.me.clone() else {
            return Ok(());
        };
        let _round = self.members_round.lock().await;
        let house = config::house_groups(&self.plenums);
        if let Some(halt) = membership::halt(
            snapshot,
            house.iter().map(String::as_str),
            self.stale_after,
            now.into(),
        ) {
            error!("Members: {halt}; no room is changed");
            return Err(halt.to_string());
        }
        // per person: the plenums they are wanted in without a usable account, and the rooms
        // a deactivated one is removed from
        let mut unreachable: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut deactivated: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        // per person: the handover of their other accounts, over every room it runs in
        let mut handovers: BTreeMap<String, HandoverNews> = BTreeMap::new();
        for (room, here) in self.managed_rooms() {
            let rules: Vec<Rule> = here
                .iter()
                .filter_map(|p| room_rule(p, &house, &self.subtenant_groups))
                .collect();
            match self
                .sync_room(snapshot, &room, &here, &rules, &me, now)
                .await
            {
                Ok(Some(plan)) => {
                    let label = room_label(&here);
                    for (id, h) in &plan.handover {
                        let Ok(chosen) = OwnedUserId::try_from(h.chosen.as_str()) else {
                            continue;
                        };
                        if h.outgoing.is_empty() {
                            continue;
                        }
                        let until = h.until(&self.grace);
                        let news = handovers.entry(id.clone()).or_insert_with(|| HandoverNews {
                            chosen,
                            accounts: BTreeSet::new(),
                            rooms: BTreeSet::new(),
                            since: h.since,
                            until,
                            pending: false,
                            waiting: false,
                            absent: BTreeSet::new(),
                        });
                        match h.presence {
                            Presence::Joined => {}
                            Presence::Invited => {
                                news.pending = true;
                                news.waiting |= h.joined.is_none();
                            }
                            Presence::Absent => {
                                news.absent.insert(label.clone());
                            }
                        }
                        news.accounts.extend(h.outgoing.iter().cloned());
                        news.rooms.insert(label.clone());
                        news.since = news.since.min(h.since);
                        news.until = news.until.max(until);
                    }
                    for id in plan.unreachable {
                        unreachable.entry(id).or_default().insert(label.clone());
                    }
                    for person in plan.remove.into_iter().filter_map(|r| r.deactivated) {
                        deactivated.entry(person).or_default().insert(label.clone());
                    }
                }
                Ok(None) => {}
                Err(e) => warn!(%room, "Members: {e:#}"),
            }
        }
        self.tell_about_people(snapshot, &unreachable, &deactivated, &handovers, now)
            .await;
        Ok(())
    }

    /// One room's round; None when it is left alone (an unknown group).
    async fn sync_room(
        &self,
        snapshot: &Snapshot,
        room: &RoomId,
        here: &[&Plenum],
        rules: &[Rule],
        me: &UserId,
        now: DateTime<Utc>,
    ) -> Result<Option<membership::Plan>> {
        let current = self.chat.members(room).await?;
        let mut st = self.state.lock().await;
        let remembered = st.rooms.entry(room.to_string()).or_default();
        let plan = match membership::plan(
            snapshot,
            rules,
            &current,
            &self.keep,
            me,
            remembered,
            &self.grace,
            now,
        ) {
            Ok(plan) => plan,
            Err(skip) => {
                warn!(%room, "Members: {skip}; the room is left as it is");
                return Ok(None);
            }
        };
        remembered.forget_others(&plan.tolerated);
        remembered.handover = plan.handover.clone();
        for account in &plan.frozen {
            warn!(%room, %account, "Members: two people claim the account; neither invited nor removed");
        }
        let gate = membership::gate(remembered, &plan.remove, plan.humans, now);
        let groups: Vec<&str> = rules.iter().map(|r| r.group.as_str()).collect();
        let required: BTreeSet<&str> = rules
            .iter()
            .flat_map(|r| r.require.iter().map(String::as_str))
            .collect();
        let reason = if required.is_empty() {
            format!("not in the group {}", groups.join(", "))
        } else {
            format!(
                "not in the group {} or in none of {}",
                groups.join(", "),
                required.into_iter().collect::<Vec<_>>().join(", ")
            )
        };
        match gate {
            Gate::Go => {
                for r in &plan.remove {
                    let user = &r.account;
                    // what the person sees: an account they gave up gets its successor named
                    let (reason, why) = match &r.replaced_by {
                        Some(chosen) => (replaced_reason(chosen), "the handover is over"),
                        None => (reason.clone(), "not in the group"),
                    };
                    match self.chat.remove(room, user, &reason).await {
                        Ok(()) => info!(%room, %user, "Members: removed ({why})"),
                        Err(e) => warn!(%room, %user, "Members: removing failed: {e:#}"),
                    }
                }
            }
            Gate::Held { limit, tell } => {
                warn!(%room, removals = plan.remove.len(), limit, "Members: too many removals at once; held until an admin confirms");
                if tell {
                    // the hold's episode (digest, since when): the same plan held again later
                    // is a new message, not a resend the homeserver drops
                    let episode = remembered
                        .hold
                        .as_ref()
                        .map(membership::Hold::episode)
                        .unwrap_or_default();
                    let digest = remembered
                        .hold
                        .as_ref()
                        .map(membership::Hold::digest)
                        .unwrap_or_default();
                    let text = hold_notice(room, here, &plan, limit, &digest);
                    let key = format!("members-hold:{room}:{episode}");
                    match self.chat.tell_admins(&text, &key).await {
                        Ok(()) => {
                            if let Some(hold) = st
                                .rooms
                                .get_mut(room.as_str())
                                .and_then(|r| r.hold.as_mut())
                            {
                                hold.told = true;
                            }
                        }
                        Err(e) => warn!(%room, "Members: telling the admins failed: {e:#}"),
                    }
                }
            }
        }
        for user in &plan.invite {
            let remembered = st.rooms.entry(room.to_string()).or_default();
            match self.chat.invite(room, user).await {
                Ok(()) => {
                    info!(%room, %user, "Members: invited (in the group)");
                    remembered.record_invited(user);
                }
                Err(e) => {
                    // an account that does not exist (yet): tried again a day later
                    info!(%room, %user, "Members: invitation failed, again in a day: {e:#}");
                    remembered.record_failed(user, now);
                }
            }
        }
        let remembered = st.rooms.entry(room.to_string()).or_default();
        remembered.record_present(&current, &plan.tolerated);
        // the handovers as the invitations left them (an account invited now is invited)
        let mut plan = plan;
        plan.handover = remembered.handover.clone();
        self.save(&st).await?;
        Ok(Some(plan))
    }

    /// The admins hear of the end of a person's stay ([`crate::stay`]): before it, on the day,
    /// and when it is overdue, each once per person and date, in their direct chats with the bot
    /// (a notice that cannot be sent is tried again at the next read).
    async fn remind_stays(&self, people: &People, now: DateTime<Utc>) {
        let today = self.today(now);
        let mut st = self.state.lock().await;
        stay::tidy(&mut st.stays, people);
        let due = stay::due(
            people,
            &self.living_groups(),
            &st.stays,
            today,
            self.stay_reminder_days,
        );
        for reminder in &due {
            let text = stay::notice(reminder, today);
            match self.chat.tell_admins(&text, &reminder.key(today)).await {
                Ok(()) => {
                    info!(person = %reminder.person.username, until = %reminder.until, stage = reminder.stage.word(), "Members: told the admins about the end of a stay");
                    stay::record(&mut st.stays, reminder);
                }
                Err(e) => {
                    warn!(person = %reminder.person.username, "Members: telling the admins failed: {e:#}")
                }
            }
        }
        self.save_or_log(&st).await;
    }

    /// The managed room an admin means: a plenum key, a room ID or an alias.
    async fn managed_room(&self, target: &str) -> Option<OwnedRoomId> {
        let managed = self.managed_rooms();
        let room = if let Some(p) = self.plenums.iter().find(|p| p.key == target) {
            p.room.clone()
        } else if target.starts_with('#') {
            match self.chat.resolve_alias(target).await {
                Ok(room) => room,
                Err(e) => {
                    warn!(alias = %target, "Members: the alias could not be resolved: {e:#}");
                    return None;
                }
            }
        } else {
            OwnedRoomId::try_from(target).ok()?
        };
        managed
            .into_iter()
            .find(|(r, _)| *r == room)
            .map(|(r, _)| r)
    }

    /// `!members`: the held removals and the running handovers.
    pub(super) async fn members_overview(&self, now: DateTime<Utc>) -> String {
        let st = self.state.lock().await;
        let mut lines = Vec::new();
        let mut handovers = Vec::new();
        for (room, here) in self.managed_rooms() {
            let remembered = st.rooms.get(room.as_str());
            for h in remembered
                .into_iter()
                .flat_map(|r| r.handover.values())
                .filter(|h| !h.outgoing.is_empty())
            {
                let until = h.until(&self.grace).with_timezone(&self.tz);
                let failed = remembered.is_some_and(|r| r.failed.contains_key(&h.chosen));
                let state = match h.presence {
                    Presence::Joined => String::new(),
                    Presence::Invited if h.joined.is_none() => " (invited, not joined yet)".into(),
                    Presence::Invited => " (invited again, not joined)".into(),
                    Presence::Absent => format!(
                        " ({}{}: the old {} until it is)",
                        if failed {
                            "its invitation failed"
                        } else if h.invited {
                            "declined or left after the handover's invitation"
                        } else {
                            "not in the room"
                        },
                        if h.overdue(&self.grace, now) {
                            ", past the end"
                        } else {
                            ""
                        },
                        if h.outgoing.len() == 1 {
                            "account stays"
                        } else {
                            "accounts stay"
                        },
                    ),
                };
                handovers.push(format!(
                    "- {}: {} → {}, until {}{state}",
                    room_label(&here),
                    h.outgoing.iter().cloned().collect::<Vec<_>>().join(", "),
                    h.chosen,
                    until.format("%-d %b %Y %H:%M"),
                ));
            }
            let Some(hold) = st.rooms.get(room.as_str()).and_then(|r| r.hold.as_ref()) else {
                continue;
            };
            let accounts: Vec<&str> = hold.accounts.iter().map(String::as_str).collect();
            lines.push(format!(
                "- {} (`{}`): {} removals held as `{}`{}: {}",
                room_label(&here),
                here[0].key,
                accounts.len(),
                hold.digest(),
                if hold.confirmed { ", confirmed" } else { "" },
                accounts.join(", ")
            ));
        }
        let (read, stays) = match &*self.snapshot.lock().unwrap() {
            Some(s) => (
                format!(
                    "The directory was last read {} min ago.",
                    s.age(now.into()).as_secs() / 60
                ),
                stay::overview(
                    &s.people,
                    &self.living_groups(),
                    self.today(now),
                    self.stay_reminder_days,
                ),
            ),
            None => (
                "The directory has not been read since the start.".to_owned(),
                Vec::new(),
            ),
        };
        let held = if lines.is_empty() {
            "No removals are held.".to_owned()
        } else {
            format!(
                "Held removals (`!members confirm <key> <digest>` carries out that plan once):\n{}",
                lines.join("\n")
            )
        };
        let handed = if handovers.is_empty() {
            String::new()
        } else {
            format!(
                "\n\nHandovers (other accounts of people who chose one: kept until {} days \
                 after the chosen account joined, {} days at most, and never while the chosen \
                 account is neither joined nor invited):\n{}",
                self.grace.after_join.num_days(),
                self.grace.max.num_days(),
                handovers.join("\n")
            )
        };
        let stays = if stays.is_empty() {
            String::new()
        } else {
            format!(
                "\n\nStays ending within {} days or ended (the directory's `stay_until`; \
                 nothing happens by itself):\n{}",
                self.stay_reminder_days,
                stays.join("\n")
            )
        };
        let unmanaged = self.unmanaged_rooms();
        let unmanaged = if unmanaged.is_empty() {
            String::new()
        } else {
            format!(
                "\n\nNot managed (`manage_room = false`): {}. Nobody is invited to these rooms \
                 or removed from them.",
                unmanaged.join(", ")
            )
        };
        format!("{held}{handed}{stays}{unmanaged}\n\n{read}")
    }

    /// `!members confirm <room> <digest>`: the room's held removals go once, at once if the
    /// directory's last read is fresh, and only if the plan held is the one whose digest the
    /// admin names (from the notice or `!members`) and is still the same then. Another digest:
    /// nothing is confirmed, the answer shows the plan held.
    pub(super) async fn confirm_removals(
        &self,
        target: &str,
        digest: &str,
        now: DateTime<Utc>,
    ) -> String {
        let Some(room) = self.managed_room(target).await else {
            return format!(
                "⛔ No room whose members I keep matches “{target}” (a plenum key, room ID or alias)."
            );
        };
        let key = self
            .plenums_in(&room)
            .first()
            .map_or_else(|| room.to_string(), |p| p.key.clone());
        let held: BTreeSet<String> = {
            let mut st = self.state.lock().await;
            let Some(remembered) = st.rooms.get_mut(room.as_str()) else {
                return format!("Nothing is held in {room}.");
            };
            match remembered.confirm(digest) {
                Confirm::Nothing => return format!("Nothing is held in {room}."),
                Confirm::Other {
                    digest: held,
                    accounts,
                } => {
                    let named = if digest.is_empty() {
                        "no digest was given".to_owned()
                    } else {
                        format!("not “{digest}”")
                    };
                    return format!(
                        "⛔ The plan held in {room} is `{held}` ({named}): nothing was confirmed. \
                         It removes {n}: {list}.\n\nIf that is right: `!members confirm {key} {held}`.",
                        n = accounts.len(),
                        list = accounts.join(", "),
                    );
                }
                Confirm::Confirmed => remembered
                    .hold
                    .as_ref()
                    .map(|h| h.accounts.clone())
                    .unwrap_or_default(),
            }
        };
        {
            let st = self.state.lock().await;
            if let Err(e) = self.save(&st).await {
                error!("{e:#}");
                return "⚠️ The confirmation could not be saved; nothing changed.".to_owned();
            }
        }
        let snapshot = self.snapshot.lock().unwrap().clone();
        if let Some(snapshot) = snapshot {
            if let Err(why) = self.sync_members(&snapshot, now).await {
                return format!(
                    "Confirmed, but nothing changes now ({why}): the removals go at the next \
                     good read of the directory if the plan is still the same."
                );
            }
        }
        let hold = self
            .state
            .lock()
            .await
            .rooms
            .get(room.as_str())
            .and_then(|r| r.hold.clone());
        match hold {
            None => {
                // who of the plan is gone now (a kick that failed is in the log)
                let here: BTreeSet<String> = match self.chat.members(&room).await {
                    Ok(current) => current.iter().map(|m| m.id.to_string()).collect(),
                    Err(e) => {
                        warn!(%room, "Members: reading the room after the removals: {e:#}");
                        BTreeSet::new()
                    }
                };
                let (still, gone): (Vec<&String>, Vec<&String>) =
                    held.iter().partition(|a| here.contains(*a));
                let list =
                    |v: &[&String]| v.iter().map(|a| a.as_str()).collect::<Vec<_>>().join(", ");
                let mut answer = format!(
                    "✅ The held removals in {room} were carried out: removed {}.",
                    if gone.is_empty() {
                        "nobody".to_owned()
                    } else {
                        list(&gone)
                    }
                );
                if !still.is_empty() {
                    answer.push_str(&format!(
                        " Still there (removing failed, see the log): {}.",
                        list(&still)
                    ));
                }
                answer
            }
            Some(hold) if hold.confirmed => format!(
                "Confirmed: the removals in {room} go at the next good read of the directory, \
                 if the plan is still the same."
            ),
            Some(_) => format!(
                "The plan for {room} changed since it was held: nothing was removed. The admins \
                 hear of the new one."
            ),
        }
    }
}

/// A name as it is compared: lower case, whitespace collapsed.
fn name_key(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// The rule of a plenum's room (`crate::membership::Rule`): its group, and who of it
/// counts: its `require_group`. A kitchen (access `members`) that requires the house's group
/// (`house`, the default) takes the members who live here, so `subtenant_groups` count too;
/// the house plenum's room (its own group, no requirement) and a private plenum's (finance)
/// never take them. None without a group.
pub(crate) fn room_rule(
    p: &Plenum,
    house: &BTreeSet<String>,
    subtenant_groups: &[String],
) -> Option<Rule> {
    let group = p.group.clone()?;
    let mut require: Vec<String> = p.require_group.iter().cloned().collect();
    let lives_here =
        p.access == Access::Members && p.require_group.as_ref().is_some_and(|r| house.contains(r));
    if lives_here {
        require.extend(subtenant_groups.iter().cloned());
    }
    require.sort();
    require.dedup();
    Some(Rule { group, require })
}

/// A room by its plenums' names.
fn room_label(here: &[&Plenum]) -> String {
    here.iter()
        .map(|p| p.name.as_str())
        .collect::<Vec<_>>()
        .join(" / ")
}

/// The reason a removed outgoing account sees (German: what the house speaks).
fn replaced_reason(chosen: &UserId) -> String {
    format!("Ersetzt durch dein gewähltes Konto {chosen} (Einstellungen → Matrix-Konten)")
}

fn hold_notice(
    room: &RoomId,
    here: &[&Plenum],
    plan: &membership::Plan,
    limit: usize,
    digest: &str,
) -> String {
    let accounts: Vec<String> = plan
        .remove
        .iter()
        .map(|r| match &r.replaced_by {
            Some(chosen) => format!("{} (handed over to {chosen})", r.account),
            None => r.account.to_string(),
        })
        .collect();
    format!(
        "⏸️ **Members: {n} removals held** in {label} ({room}): more than {limit} at once \
         ({humans} people in the room), so nobody is removed there until an admin confirms. \
         They would be: {list}.\n\n\
         Invitations still go out. If this is right: `!members confirm {key} {digest}` here \
         (this plan only: a changed one is held anew). If the directory is wrong, fix it \
         there: the hold ends by itself when the plan shrinks.",
        n = accounts.len(),
        label = room_label(here),
        humans = plan.humans,
        list = accounts.join(", "),
        key = here[0].key,
    )
}
