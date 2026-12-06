//! What people and the admins hear after a members' round: the handover of a person's other
//! accounts, and the admins' notices about accounts (claimed twice, unusable, not invitable,
//! deactivated). Everything is keyed by the person's username.

use super::*;

impl<W: Wiki, C: Chat> Engine<W, C> {
    /// After the rooms: tell each person with outgoing accounts until when these stay (once
    /// per handover, at their address), and tell the admins once about a preference that
    /// cannot be used, an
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
            .filter_map(|(name, rooms)| {
                let person = people.by_username(name)?;
                Some(unreachable_line(person, people.contact(person), rooms))
            })
            .collect();
        if st.people.unreachable_is_news(&lines) {
            let text = unreachable_notice(&lines);
            let key = format!("members-unreachable:{}:{day}", membership::digest(&lines));
            match self.chat.tell_admins(&text, &key).await {
                Ok(()) => st.people.record_unreachable(lines),
                Err(e) => warn!("Members: telling the admins failed: {e:#}"),
            }
        } else {
            // shrunk or the same: remembered, so who comes back is news again
            st.people.record_unreachable(lines);
        }
        for name in unreachable.keys() {
            let Some(person) = people.by_username(name) else {
                continue;
            };
            let Contact::Invalid(why) = people.contact(person) else {
                continue;
            };
            if st.people.invalid.contains(name) {
                continue;
            }
            let text = invalid_notice(person, why);
            let preferred = person
                .matrix
                .preferred
                .as_ref()
                .map_or_else(|| person.matrix.house.to_string(), ToString::to_string);
            match self
                .chat
                .tell_admins(&text, &format!("members-invalid:{name}:{preferred}:{day}"))
                .await
            {
                Ok(()) => {
                    st.people.invalid.insert(name.clone());
                }
                Err(e) => {
                    warn!(person = %person.username, "Members: telling the admins failed: {e:#}")
                }
            }
        }
        for (name, news) in handovers {
            if !st.people.handover_is_news(name, &news.chosen) {
                continue;
            }
            let Some(person) = people.by_username(name) else {
                continue;
            };
            let text = handover_message(
                person,
                news,
                self.grace.after_join,
                self.me.as_deref(),
                self.tz,
            );
            let key = format!(
                "members-handover:{name}:{}:{}",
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
            st.people.record_handover(name, &news.chosen);
        }
        for (name, rooms) in deactivated {
            if st.people.deactivated.contains(name) {
                continue;
            }
            let Some(person) = people.by_username(name) else {
                continue;
            };
            let text = deactivated_notice(person, rooms);
            let key = format!(
                "members-deactivated:{name}:{}:{day}",
                membership::digest(rooms)
            );
            match self.chat.tell_admins(&text, &key).await {
                Ok(()) => {
                    st.people.deactivated.insert(name.clone());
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
         Take it off the person whose account it is not (`!link unset <username> <account>`).",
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
        Contact::Invalid(_) => "their preferred account cannot be used",
        Contact::Chosen(_) => "no usable account",
    };
    format!(
        "{} ({why}): {}",
        crate::minutes::literal(&person.username),
        rooms.iter().cloned().collect::<Vec<_>>().join(", ")
    )
}

/// Who is wanted in a room but cannot be invited, for the admins.
pub(super) fn unreachable_notice(lines: &BTreeSet<String>) -> String {
    format!(
        "📭 **Members: {n} {people} cannot be invited** to the rooms they belong in until \
         their preferred Matrix account can be used (where they are already, they stay). They \
         choose another with `!link prefer` in a direct chat with me.\n{list}",
        n = lines.len(),
        people = if lines.len() == 1 { "person" } else { "people" },
        list = lines
            .iter()
            .map(|l| format!("- {l}"))
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

pub(super) fn invalid_notice(person: &mxbot_common::directory::Person, why: Invalid) -> String {
    let chosen = person
        .matrix
        .preferred
        .as_ref()
        .unwrap_or(&person.matrix.house);
    let why = match why {
        Invalid::NotTheirs => "it is not one of their linked accounts",
        Invalid::Conflict => "another active person claims it too",
    };
    format!(
        "⚠️ **Members:** {user} prefers {chosen} as their Matrix account, which cannot be used: \
         {why}. Nobody new is invited for them until that is fixed (`!link prefer`).",
        user = crate::minutes::literal(&person.username),
    )
}

pub(super) fn deactivated_notice(
    person: &mxbot_common::directory::Person,
    rooms: &BTreeSet<String>,
) -> String {
    let accounts: Vec<&str> = person.accounts().map(|a| a.as_str()).collect();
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

/// What a person hears once per handover, at their address (German).
fn handover_message(
    person: &mxbot_common::directory::Person,
    news: &HandoverNews,
    after_join: Duration,
    me: Option<&UserId>,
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
    let bot = me.map_or("mir".to_owned(), |m| format!("mir ({m})"));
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
         Willst du ein anderes Konto nutzen, schreib `!link` in einem Direktchat mit {bot}.",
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
