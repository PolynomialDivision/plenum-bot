//! What people and the admins hear after a members' round: the request to choose an
//! account, the handover of a person's other accounts, and the admins' notices about
//! accounts (claimed twice, unusable, not invitable, deactivated).

use super::*;

impl<W: Wiki, C: Chat> Engine<W, C> {
    /// After the rooms: ask who has no usable account to choose one (`ask_to_choose`), tell
    /// who chose an account until when their other accounts stay (once per handover, at the
    /// chosen account), and tell the admins once about a choice that cannot be used, an
    /// account two people claim, who cannot be invited (the list, again when someone is added
    /// to it) and deactivated people still in a room. Every notice's key names its episode
    /// (the day it was found, what it is about, when a handover began), since the homeserver
    /// drops a key it has seen before.
    pub(super) async fn tell_about_people(
        &self,
        snapshot: &Snapshot,
        unreachable: &BTreeMap<String, BTreeSet<String>>,
        deactivated: &BTreeMap<String, BTreeSet<String>>,
        handovers: &BTreeMap<String, HandoverNews>,
        now: DateTime<Utc>,
    ) {
        let people = &snapshot.people;
        let day = now.date_naive();
        let mut st = self.state.lock().await;
        st.people.tidy(people);
        for (account, names) in st.people.untold_conflicts(people) {
            warn!(%account, claimants = %names.join(", "), "Members: two people claim the account");
            let key = format!(
                "members-conflict:{account}:{}:{day}",
                membership::digest(&names)
            );
            match self
                .chat
                .tell_admins(&conflict_notice(&account, &names), &key)
                .await
            {
                Ok(()) => st.people.record_conflict(&account, &names),
                Err(e) => warn!(%account, "Members: telling the admins failed: {e:#}"),
            }
        }
        let lines: BTreeSet<String> = unreachable
            .iter()
            .filter_map(|(id, rooms)| {
                let person = people.by_id(id)?;
                Some(unreachable_line(person, people.contact(person), rooms))
            })
            .collect();
        if st.people.unreachable_is_news(&lines) {
            let text = unreachable_notice(&lines, self.ask_to_choose && self.choose_url.is_some());
            let key = format!("members-unreachable:{}:{day}", membership::digest(&lines));
            match self.chat.tell_admins(&text, &key).await {
                Ok(()) => st.people.record_unreachable(lines),
                Err(e) => warn!("Members: telling the admins failed: {e:#}"),
            }
        } else {
            // shrunk or the same: remembered, so who comes back is news again
            st.people.record_unreachable(lines);
        }
        for (id, rooms) in unreachable {
            let Some(person) = people.by_id(id) else {
                continue;
            };
            if let Contact::Invalid(why) = people.contact(person) {
                if !st.people.invalid.contains(id) {
                    let text = invalid_notice(person, why, self.choose_url.as_deref());
                    let chosen = match &person.choice {
                        Choice::Account(a) => a.to_string(),
                        _ => "malformed".to_owned(),
                    };
                    match self
                        .chat
                        .tell_admins(&text, &format!("members-invalid:{id}:{chosen}:{day}"))
                        .await
                    {
                        Ok(()) => {
                            st.people.invalid.insert(id.clone());
                        }
                        Err(e) => {
                            warn!(person = %person.username, "Members: telling the admins failed: {e:#}")
                        }
                    }
                }
            }
            let Some(url) = self.choose_url.as_deref().filter(|_| self.ask_to_choose) else {
                continue;
            };
            if !st.people.may_ask(id, now) {
                continue;
            }
            // every account of theirs (house account and links): where they read
            let to: Vec<&UserId> = people.accounts(person).collect();
            let times = st.people.asked.get(id).map_or(0, |a| a.times);
            let text = choose_message(person, rooms, url, self.me.as_deref());
            let mut later = false;
            for account in &to {
                let key = format!("members-ask:{id}:{times}:{day}:{account}");
                match self.chat.message_person(account, &text, &key).await {
                    Ok(()) => {
                        info!(person = %person.username, %account, "Members: asked to choose an account")
                    }
                    Err(e) if e.is::<AskAgain>() => {
                        info!(person = %person.username, %account, "Members: asking to choose waits for the next round: {e:#}");
                        later = true;
                    }
                    Err(e) => {
                        info!(person = %person.username, %account, "Members: asking to choose failed: {e:#}")
                    }
                }
            }
            // counted when tried: an account that does not exist yet is not asked every round;
            // one the server could not judge is asked again next round (the others drop the
            // same key again)
            if !later {
                st.people.record_asked(id, now);
            }
        }
        for (id, news) in handovers {
            if !st.people.handover_is_news(id, &news.chosen) {
                continue;
            }
            let Some(person) = people.by_id(id) else {
                continue;
            };
            let text = handover_message(
                person,
                news,
                self.grace.after_join,
                self.choose_url.as_deref(),
                self.tz,
            );
            let key = format!(
                "members-handover:{id}:{}:{}",
                news.chosen,
                news.since.to_rfc3339()
            );
            let to = &news.chosen;
            match self.chat.message_person(to, &text, &key).await {
                Ok(()) => {
                    info!(person = %person.username, account = %to, "Members: told about the handover")
                }
                Err(e) if e.is::<AskAgain>() => {
                    info!(person = %person.username, account = %to, "Members: telling about the handover waits for the next round: {e:#}");
                    continue;
                }
                Err(e) => {
                    // the admins see it in `!members`; the kick names the chosen account too
                    info!(person = %person.username, account = %to, "Members: telling about the handover failed: {e:#}")
                }
            }
            // told when tried, like asking: an account that cannot be written to is not tried
            // every round
            st.people.record_handover(id, &news.chosen);
        }
        for (id, rooms) in deactivated {
            if st.people.deactivated.contains(id) {
                continue;
            }
            let Some(person) = people.by_id(id) else {
                continue;
            };
            let text = deactivated_notice(person, rooms);
            let key = format!(
                "members-deactivated:{id}:{}:{day}",
                membership::digest(rooms)
            );
            match self.chat.tell_admins(&text, &key).await {
                Ok(()) => {
                    st.people.deactivated.insert(id.clone());
                }
                Err(e) => {
                    warn!(person = %person.username, "Members: telling the admins failed: {e:#}")
                }
            }
        }
        self.save_or_log(&st).await;
    }
}

/// A person's handover over every room it runs in, for their notice.
pub(super) struct HandoverNews {
    /// The account they chose: the one written to.
    pub(super) chosen: OwnedUserId,
    /// Their other accounts kept for now.
    pub(super) accounts: BTreeSet<String>,
    /// The rooms (by their plenums' names) these are in.
    pub(super) rooms: BTreeSet<String>,
    /// When the earliest of the rooms' handovers began: the notice's episode.
    pub(super) since: DateTime<Utc>,
    /// When the last of them ends at the latest.
    pub(super) until: DateTime<Utc>,
    /// The chosen account has an invitation it has not accepted in one of the rooms.
    pub(super) pending: bool,
    /// …and it never joined there: the handover ends a while after it does.
    pub(super) waiting: bool,
    /// The rooms the chosen account is neither joined nor invited to (its invitation failed,
    /// or it declined or left): the old accounts stay there until it is.
    pub(super) absent: BTreeSet<String>,
}

/// An account two or more active people claim: it counts for nobody.
pub(super) fn conflict_notice(account: &UserId, names: &[&str]) -> String {
    format!(
        "⚠️ **Members:** {account} is a Matrix account of {names} in the directory. It counts \
         for none of them: it is not invited, and stays only in rooms one of them belongs in. \
         Take it off the person whose account it is not (the link, or their chosen account).",
        names = names
            .iter()
            .map(|name| crate::minutes::literal(name))
            .collect::<Vec<_>>()
            .join(" and "),
    )
}

/// One person who cannot be invited, as the admins' list shows them.
pub(super) fn unreachable_line(
    person: &mxbot_common::directory::Person,
    contact: Contact,
    rooms: &BTreeSet<String>,
) -> String {
    let why = match contact {
        Contact::Invalid(_) => "their choice cannot be used",
        _ => "has not chosen",
    };
    format!(
        "{} ({why}): {}",
        crate::minutes::literal(&person.username),
        rooms.iter().cloned().collect::<Vec<_>>().join(", ")
    )
}

/// Who is wanted in a room but cannot be invited, for the admins.
pub(super) fn unreachable_notice(lines: &BTreeSet<String>, asking: bool) -> String {
    let asked = if asking {
        "I ask each of them to choose (`ask_to_choose`)."
    } else {
        "Nobody asks them: `[members] ask_to_choose` is off (house-infra matrix.yml, plenum-bot's \
         `members`), so tell them, or switch it on."
    };
    format!(
        "📭 **Members: {n} {people} cannot be invited** to the rooms they belong in until \
         they choose their Matrix account (where they are already, they stay). {asked}\n{list}",
        n = lines.len(),
        people = if lines.len() == 1 { "person" } else { "people" },
        list = lines
            .iter()
            .map(|l| format!("- {l}"))
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

pub(super) fn invalid_notice(
    person: &mxbot_common::directory::Person,
    why: Invalid,
    url: Option<&str>,
) -> String {
    let chosen = match &person.choice {
        Choice::Account(id) => id.to_string(),
        _ => "something that is no Matrix ID".to_owned(),
    };
    let why = match why {
        Invalid::Malformed => "it is no Matrix ID",
        Invalid::NotTheirs => "it is neither their house account nor one of their links",
        Invalid::Conflict => "another active person claims it too",
    };
    let fix = url.map_or(String::new(), |u| format!(" ({u})"));
    format!(
        "⚠️ **Members:** {user} chose {chosen} as their Matrix account, which cannot be used: \
         {why}. Nobody new is invited for them until they choose again{fix}.",
        user = crate::minutes::literal(&person.username),
    )
}

pub(super) fn deactivated_notice(
    person: &mxbot_common::directory::Person,
    rooms: &BTreeSet<String>,
) -> String {
    let accounts: Vec<&str> = person.accounts.iter().map(|a| a.as_str()).collect();
    format!(
        "🚪 **Members:** {user} is deactivated in the directory and goes out of {rooms} (held \
         removals once confirmed). Their Matrix account ({accounts}) is still active: logging \
         it out or suspending it is a human step (house-infra docs/OPERATIONS.md, offboarding).",
        user = crate::minutes::literal(&person.username),
        rooms = rooms.iter().cloned().collect::<Vec<_>>().join(", "),
        accounts = accounts.join(", "),
    )
}

/// "a", "a und b", "a, b und c".
fn german_list(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} und {last}", rest.join(", ")),
    }
}

/// What a person who chose an account hears once per handover, at that account (German).
fn handover_message(
    person: &mxbot_common::directory::Person,
    news: &HandoverNews,
    after_join: Duration,
    url: Option<&str>,
    tz: Tz,
) -> String {
    let name = if person.name.trim().is_empty() {
        person.username.as_str()
    } else {
        person.name.trim()
    };
    let accounts: Vec<&str> = news.accounts.iter().map(String::as_str).collect();
    let rooms: Vec<&str> = news.rooms.iter().map(String::as_str).collect();
    let days = match after_join.num_days() {
        1 => "einen Tag".to_owned(),
        n => format!("{n} Tage"),
    };
    let fix = url.map_or(String::new(), |u| format!(" ({u})"));
    let join = match (news.pending, news.waiting) {
        (true, true) => format!(
            " Nimm die Einladung an {chosen} an: {days} danach ist der Wechsel dort fertig \
             (früher als dieses Datum).",
            chosen = news.chosen,
        ),
        (true, false) => format!(" Nimm die Einladung an {chosen} an.", chosen = news.chosen),
        _ => String::new(),
    };
    let absent: Vec<&str> = news.absent.iter().map(String::as_str).collect();
    let missing = if absent.is_empty() {
        String::new()
    } else {
        format!(
            " In {rooms} ist {chosen} gerade weder drin noch eingeladen (die Einladung ging \
             nicht durch oder wurde abgelehnt): dort {stay} {old}, bis {chosen} im Raum ist.",
            rooms = german_list(&absent),
            chosen = news.chosen,
            stay = if accounts.len() == 1 {
                "bleibt"
            } else {
                "bleiben"
            },
            old = german_list(&accounts),
        )
    };
    format!(
        "🔁 Hallo {name}! Dein Konto für die Hausräume ist jetzt {chosen}. {old} {stays} noch \
         bis spätestens {until} in {rooms}, danach nur noch {chosen}.{join}{missing}\n\n\
         Willst du ein anderes Konto nutzen, ändere es in den Einstellungen unter \
         „Matrix-Konten“{fix}.",
        chosen = news.chosen,
        old = german_list(&accounts),
        stays = if accounts.len() == 1 {
            "bleibt"
        } else {
            "bleiben"
        },
        until = news
            .until
            .with_timezone(&tz)
            .format("%-d.%-m.%Y, %H:%M Uhr"),
        rooms = german_list(&rooms),
    )
}

/// The request to choose an account (German: what the house speaks).
fn choose_message(
    person: &mxbot_common::directory::Person,
    rooms: &BTreeSet<String>,
    url: &str,
    me: Option<&UserId>,
) -> String {
    let name = if person.name.trim().is_empty() {
        person.username.as_str()
    } else {
        person.name.trim()
    };
    let house = person
        .house
        .as_ref()
        .map_or(String::new(), |h| format!(" ({h})"));
    let bot = me.map_or("mich".to_owned(), |m| format!("mich ({m})"));
    format!(
        "👋 Hallo {name}! Damit dich die Bots des Hauses in deine Räume einladen können \
         ({rooms}), wähle bitte einmal dein Matrix-Konto fürs Haus:\n\n{url}\n\n\
         Dort nimmst du dein Hauskonto{house} oder ein anderes Konto, das du vorher verknüpfst: \
         schreib dazu von diesem anderen Konto aus `!link {username}` an {bot} und gib den Code \
         dort ein.\n\n\
         Bis du gewählt hast, lade ich dich in keinen Raum neu ein; wo du schon bist, bleibst du.",
        rooms = rooms.iter().cloned().collect::<Vec<_>>().join(", "),
        username = person.username,
    )
}
