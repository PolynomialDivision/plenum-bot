//! The config file: `[matrix]` and `[security]` (mxbot-common), `[outline]`, `[calendar]`
//! (the plenums' Nextcloud calendars, where the dates are), `[defaults]`,
//! `[directory]` (who is in which group), `[members]` (the rooms' members follow the groups)
//! and one `[[plenum]]` table per plenum.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use anyhow::{bail, Context, Result};
use chrono_tz::Tz;
use mxbot_common::{
    config::{MatrixConfig, SecurityConfig},
    directory::DirectoryConfig,
    matrix_sdk::ruma::{OwnedRoomId, OwnedUserId},
};
use serde::{Deserialize, Serialize};

use crate::membership::Grace;

/// Environment variable with the Outline API key (overrides `[outline] api_key`).
pub const API_KEY_ENV: &str = "OUTLINE_API_KEY";

#[derive(Deserialize)]
pub struct Config {
    pub matrix: MatrixConfig,
    #[serde(default)]
    pub security: SecurityConfig,
    pub outline: OutlineConfig,
    pub calendar: CalendarConfig,
    #[serde(default)]
    pub defaults: Defaults,
    /// Not used any more: the bot makes no PDFs (removed on 2026-12-03). The table is still
    /// taken, whatever is in it, and main.rs warns once at the start: the deployed file keeps
    /// `[pdf] enabled = false` for a while, so that an image from before makes no PDFs either
    /// (after a rollback too), and that file must not stop this version from starting. Read
    /// as a value, not skipped: `MXBOT_STRICT_CONFIG` refuses a table the config only skips
    /// (`serde::de::IgnoredAny`) like one it does not know.
    #[serde(default)]
    pub pdf: Option<serde_json::Value>,
    #[serde(default)]
    pub directory: Option<DirectoryConfig>,
    #[serde(default)]
    pub members: MembersConfig,
    #[serde(rename = "plenum", default)]
    pub plenums: Vec<PlenumConfig>,
    /// A top-level table: an image from before ignores it (`[defaults]` and `[[plenum]]`
    /// refuse keys they do not know, which would stop it after a rollback).
    #[serde(default)]
    pub pages: PagesConfig,
    /// Minutes posted in a plenum's room (docs/CHAT-MINUTES.md). Top-level for the same reason
    /// as `[pages]`.
    #[serde(default)]
    pub minutes: MinutesConfig,
    /// Topics from the chat besides `!top`. Top-level for the same reason as `[pages]`.
    #[serde(default)]
    pub topics: TopicsConfig,
}

/// `[topics]`: on by default.
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields, default)]
pub struct TopicsConfig {
    /// 📌 on a message in a plenum's room makes it a topic, as `!top` as a reply to it does;
    /// false: 📌 does nothing.
    pub pin_reaction: bool,
}

impl Default for TopicsConfig {
    fn default() -> Self {
        Self { pin_reaction: true }
    }
}

/// The longest `[minutes] wait_days`.
pub const MINUTES_DAYS_MAX: u32 = 30;

/// `[minutes]`: off by default; without `from_chat` none of the other keys does anything.
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields, default)]
pub struct MinutesConfig {
    /// Take minutes posted in a plenum's room into the wiki.
    pub from_chat: bool,
    /// A meeting whose page has no result waits this many days after its end for minutes
    /// from the chat before it closes empty (0: it closes as without chat minutes).
    pub wait_days: u32,
    /// Retired ([`Config::retired`]): the room is not reminded of missing minutes, nothing
    /// is pinned, and the template comes only when someone asks for it.
    pub nudge_days: Option<u32>,
    pub pin: Option<bool>,
    pub template: Option<bool>,
}

impl Default for MinutesConfig {
    fn default() -> Self {
        Self {
            from_chat: false,
            wait_days: 7,
            nudge_days: None,
            pin: None,
            template: None,
        }
    }
}

impl MinutesConfig {
    pub fn check(&self) -> Result<()> {
        if self.wait_days > MINUTES_DAYS_MAX {
            bail!(
                "[minutes] wait_days ({}) must be 0 to {MINUTES_DAYS_MAX}",
                self.wait_days
            );
        }
        Ok(())
    }
}

/// What `messages` chose until the bot went quiet for every plenum (docs/PLENUM-PAGES.md
/// §5): still read, so that a configuration from before starts ([`Config::retired`]).
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Messages {
    Quiet,
    All,
}

/// `[pages]`: the house's values; `[pages.plenum.<key>]` one plenum's.
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields, default)]
pub struct PagesConfig {
    /// Retired ([`Config::retired`]).
    pub messages: Option<Messages>,
    /// The people of a plenum may change its settings in its room (`!plenum set`).
    pub room_settings: bool,
    /// The next page opens this many days after the meeting before it (0: as soon as that is
    /// over); unset: only `prepare_days` before its meeting (docs/PLENUM-PAGES.md §4.1).
    pub page_after_days: Option<u32>,
    pub plenum: BTreeMap<String, PagesPlenumConfig>,
}

impl Default for PagesConfig {
    fn default() -> Self {
        Self {
            messages: None,
            room_settings: true,
            page_after_days: None,
            plenum: BTreeMap::new(),
        }
    }
}

/// `[pages.plenum.<key>]` (unset: the house's).
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(deny_unknown_fields)]
pub struct PagesPlenumConfig {
    /// Retired ([`Config::retired`]).
    pub messages: Option<Messages>,
    pub room_settings: Option<bool>,
    pub page_after_days: Option<u32>,
    /// The decisions of a meeting as a box at the top of its page ([`Plenum::decision_summary`]).
    /// Set for a plenum, not for the house: a result that names decisions is wanted where
    /// the minutes are written to be read for them.
    #[serde(default)]
    pub decision_summary: bool,
}

/// The longest `prepare_days` (a page opens at most this many days before its meeting).
pub const PREPARE_DAYS_MAX: u32 = 60;

/// The longest `page_after_days`.
pub const PAGE_AFTER_DAYS_MAX: u32 = 60;

/// The longest `[members] handover_days` and `handover_max_days`: a year.
pub const HANDOVER_DAYS_MAX: u32 = 365;

/// The longest `[members] stay_reminder_days`: a year.
pub const STAY_REMINDER_DAYS_MAX: u32 = 365;

/// The rooms of plenums with a group follow it: the chosen account of each member is invited,
/// accounts of nobody in it are removed (`crate::membership`).
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields, default)]
pub struct MembersConfig {
    pub enabled: bool,
    /// Never removed (the house's bots, the room admins of the provisioner); people with
    /// power level 100 in a room are never removed either.
    pub keep: Vec<String>,
    /// After a member chose an account, their other accounts in a room stay this many days
    /// after the chosen one joined it (`crate::membership::Grace`)…
    pub handover_days: u32,
    /// …and this many days at most after the bot first saw the choice, joined or not.
    pub handover_max_days: u32,
    /// Directory groups of people who live here for a while (`subtenants`): they have a kitchen
    /// of their own. In the room of a plenum with access `members` (a kitchen) that requires the
    /// house plenum's group (`require_group`, by default), its members in one of these count as
    /// living here too; never in the house plenum's room or a private plenum's (finance).
    /// Empty (the default): only the house's group counts.
    pub subtenant_groups: Vec<String>,
    /// The admins are reminded this many days before a person's stay ends (the directory's
    /// `stay_until`), and on the day; 1 to [`STAY_REMINDER_DAYS_MAX`].
    pub stay_reminder_days: u32,
}

impl Default for MembersConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            keep: Vec::new(),
            handover_days: 7,
            handover_max_days: 30,
            subtenant_groups: Vec::new(),
            stay_reminder_days: 14,
        }
    }
}

impl MembersConfig {
    /// The handover's lengths.
    pub fn grace(&self) -> Grace {
        Grace {
            after_join: chrono::Duration::days(self.handover_days.into()),
            max: chrono::Duration::days(self.handover_max_days.into()),
        }
    }

    /// A handover lasts at least a day and at most [`HANDOVER_DAYS_MAX`] (a typo of many digits would otherwise reach
    /// past any date, and an old account would stay for good), and its longest is no shorter
    /// than the one after joining.
    pub fn check(&self) -> Result<()> {
        if self.handover_days == 0 || self.handover_max_days == 0 {
            bail!("[members] handover_days and handover_max_days must be at least 1");
        }
        if self.handover_days > HANDOVER_DAYS_MAX || self.handover_max_days > HANDOVER_DAYS_MAX {
            bail!(
                "[members] handover_days ({}) and handover_max_days ({}) must be at most \
                 {HANDOVER_DAYS_MAX}",
                self.handover_days,
                self.handover_max_days
            );
        }
        if self.handover_days > self.handover_max_days {
            bail!(
                "[members] handover_days ({}) is more than handover_max_days ({})",
                self.handover_days,
                self.handover_max_days
            );
        }
        if self.subtenant_groups.iter().any(|g| g.trim().is_empty()) {
            bail!("[members] subtenant_groups: no empty names");
        }
        if !(1..=STAY_REMINDER_DAYS_MAX).contains(&self.stay_reminder_days) {
            bail!(
                "[members] stay_reminder_days ({}) must be 1 to {STAY_REMINDER_DAYS_MAX}",
                self.stay_reminder_days
            );
        }
        Ok(())
    }

    /// `subtenant_groups`, trimmed, each once.
    pub fn subtenant_groups(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .subtenant_groups
            .iter()
            .map(|g| g.trim().to_owned())
            .filter(|g| !g.is_empty())
            .collect();
        out.sort();
        out.dedup();
        out
    }
}

/// The plenums' calendars in Nextcloud (CalDAV), owned by the bot's own account.
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct CalendarConfig {
    /// The bot's calendar home: `https://cloud.example.org/remote.php/dav/calendars/plenum-bot/`.
    pub url: String,
    pub username: String,
    /// Environment variable with the account's app password (never in the config).
    #[serde(default = "default_caldav_password_env")]
    pub password_env: String,
    /// How often the calendars are read again.
    #[serde(default = "default_calendar_refresh")]
    pub refresh_minutes: u64,
    /// Make missing calendars and keep their shares (false: only read them).
    #[serde(default = "yes")]
    pub manage: bool,
    /// The Nextcloud group of everyone in the house (edits the house plenum's calendar, reads
    /// the kitchens').
    #[serde(default = "default_house_group")]
    pub house_group: String,
    /// Nextcloud users who read every calendar that is not private (calendar-bot).
    #[serde(default)]
    pub readers: Vec<String>,
    /// Where people open the calendars (the Nextcloud calendar app), for the links.
    #[serde(default)]
    pub web_url: String,
}

impl CalendarConfig {
    pub fn refresh(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.refresh_minutes.max(1) * 60)
    }
}

fn default_caldav_password_env() -> String {
    "CALDAV_PASSWORD".to_owned()
}

fn default_calendar_refresh() -> u64 {
    5
}

fn yes() -> bool {
    true
}

fn default_house_group() -> String {
    "residents".to_owned()
}

/// Who may read and write a plenum's collection in the wiki.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    /// Everyone in the wiki reads and writes (the house plenum).
    #[default]
    House,
    /// Everyone reads, the plenum's group writes (a kitchen).
    Members,
    /// Only the plenum's group sees it (the finance group); not even the wiki's admins, unless
    /// they are in the group (checked against Outline 1.11.0, 2026-10-22).
    Private,
}

/// What of a meeting's minutes goes into the plenum's room. The minutes are made, closed,
/// filed and kept in the wiki the same way in every mode; only the chat differs. Ordered
/// from the most to the least shared.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Publication {
    /// The link before the meeting, a summary after it (decisions, open tasks, who has a
    /// task is mentioned): how it always was.
    #[default]
    Full,
    /// Only the links: the announcement, the reminder and that the minutes are closed, with
    /// the link to them; no decisions or tasks.
    Link,
    /// Nothing from the wiki: when the meeting is, that it is cancelled or closed, without a
    /// link, an agenda count or a summary.
    Confidential,
}

impl Publication {
    /// The word of the chat command (`!minutes confidential`).
    pub fn from_word(word: &str) -> Option<Self> {
        match word.to_lowercase().as_str() {
            "full" | "summary" => Some(Self::Full),
            "link" | "links" => Some(Self::Link),
            "confidential" => Some(Self::Confidential),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Link => "link",
            Self::Confidential => "confidential",
        }
    }
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct OutlineConfig {
    /// Where the bot reaches the API, e.g. `http://outline:3000` (no `/api`).
    pub url: String,
    /// The address people open, for the links in the chat; default `url`.
    #[serde(default)]
    pub public_url: Option<String>,
    /// Better in the environment ([`API_KEY_ENV`]).
    #[serde(default)]
    pub api_key: String,
    #[serde(default = "default_timeout")]
    pub timeout_secs: u64,
}

fn default_timeout() -> u64 {
    30
}

/// Values every plenum gets unless its own table says otherwise.
#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields, default)]
pub struct Defaults {
    pub timezone: String,
    /// The meeting's page is made this many days before the meeting.
    pub prepare_days: u32,
    /// Retired ([`Config::retired`]): the one message is at the start.
    pub remind_minutes: Option<u32>,
    pub duration_minutes: u32,
    /// The protocol is closed (decisions collected) this many hours after the end, unless
    /// someone says `!minutes done` earlier.
    pub close_after_hours: u32,
    /// What of a meeting's minutes goes into the chat, unless it is set for the meeting
    /// (`!minutes link`, `!minutes confidential`).
    pub publication: Publication,
}

impl Default for Defaults {
    fn default() -> Self {
        Self {
            timezone: "Europe/Berlin".to_owned(),
            prepare_days: 3,
            remind_minutes: None,
            duration_minutes: 120,
            close_after_hours: 12,
            publication: Publication::Full,
        }
    }
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct PlenumConfig {
    /// Short name for commands and the state file: `house`, `kitchen-floor-1`. Never renamed
    /// once used: the state, the default calendar and the commands follow it.
    pub key: String,
    /// Shown in titles and messages: "House plenum".
    pub name: String,
    /// The room the plenum belongs to (announcements, `!top`, the summary).
    pub room: String,
    /// The Outline collection of its protocols (created if missing; may be shared).
    pub collection: String,
    /// Its calendar in the bot's Nextcloud account (the URL's last part); default
    /// `plenum-<key>`. Never renamed once used: a new name is a new, empty calendar.
    #[serde(default)]
    pub calendar: Option<String>,
    #[serde(default)]
    pub prepare_days: Option<u32>,
    /// Retired ([`Config::retired`]).
    #[serde(default)]
    pub remind_minutes: Option<u32>,
    #[serde(default)]
    pub duration_minutes: Option<u32>,
    #[serde(default)]
    pub close_after_hours: Option<u32>,
    /// Who may close the minutes while the meeting is still on (`!minutes done` before its
    /// end); the bot's admins always may. After the end, everyone in the room may when this
    /// is empty, else only they.
    #[serde(default)]
    pub organizers: Vec<String>,
    /// The directory group the plenum belongs to: its room's members and the wiki's editors
    /// follow it. None: a room nobody manages.
    #[serde(default)]
    pub group: Option<String>,
    /// Only who is also in this directory group counts as a member of `group` (a former
    /// resident still in a kitchen's group is neither kept nor invited). Default for a plenum
    /// with access `members` or `private`: the group of the house plenum (access `house`), if
    /// it has one; `""`: no such rule.
    #[serde(default)]
    pub require_group: Option<String>,
    /// false: the bot neither invites to the plenum's room nor removes from it (the wiki's
    /// editors still follow `group`, and a room shared with such a plenum is left alone too).
    /// Default true.
    #[serde(default = "yes")]
    pub manage_room: bool,
    #[serde(default)]
    pub access: Access,
    /// What of its meetings' minutes goes into its room, unless set for a meeting in the chat
    /// (`full`, `link`, `confidential`); default `[defaults] publication`.
    #[serde(default)]
    pub publication: Option<Publication>,
}

/// A plenum with every default applied and every ID parsed.
#[derive(Clone, Debug)]
pub struct Plenum {
    pub key: String,
    pub name: String,
    pub room: OwnedRoomId,
    pub collection: String,
    /// The calendar's slug in the bot's account.
    pub calendar: String,
    pub prepare_days: u32,
    pub duration_minutes: u32,
    pub close_after_hours: u32,
    pub organizers: HashSet<OwnedUserId>,
    pub group: Option<String>,
    /// Only the members of `group` who are in this group too count (None: all of them).
    pub require_group: Option<String>,
    /// The room's members follow `group` (false: nobody is invited to it or removed from it).
    pub manage_room: bool,
    pub access: Access,
    /// For a meeting nobody set it for.
    pub publication: Publication,
    /// The room may change its settings (`!plenum set`).
    pub room_settings: bool,
    /// `[pages] page_after_days`: the page opens this many days after the meeting before
    /// (None: only `prepare_days` before its own).
    pub page_after_days: Option<u32>,
    /// `[pages.plenum.<key>] decision_summary`: when a meeting's minutes are closed, the
    /// decisions they record go into a box at the top of its page ("Result of the plenum"),
    /// which follows the minutes from then on (`result_box.rs`). In the wiki only, never in
    /// the room. Off: the bot writes no such box and leaves those on older pages as they are.
    pub decision_summary: bool,
}

impl Plenum {
    pub fn template_title(&self) -> String {
        format!("{}: Template", self.name)
    }

    pub fn decisions_title(&self) -> String {
        format!("{}: Decisions", self.name)
    }

    pub fn overview_title(&self) -> String {
        format!("{}: Overview", self.name)
    }

    pub fn rules_title(&self) -> String {
        format!("{}: Rules", self.name)
    }

    pub fn protocols_title(&self) -> String {
        format!("{}: Minutes", self.name)
    }

    pub fn example_title(&self) -> String {
        format!("{}: Example minutes", self.name)
    }

    /// The fill-in template for minutes posted in the chat (docs/CHAT-MINUTES.md).
    pub fn chat_template_title(&self) -> String {
        format!("{}: Chat template", self.name)
    }
}

impl Config {
    pub fn api_key(&self) -> Result<String> {
        let key = std::env::var(API_KEY_ENV)
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| self.outline.api_key.clone());
        if key.trim().is_empty() {
            bail!("no Outline API key: set {API_KEY_ENV} or [outline] api_key");
        }
        Ok(key.trim().to_owned())
    }

    /// The calendar account's app password, from the environment.
    pub fn caldav_password(&self) -> Result<String> {
        let env = &self.calendar.password_env;
        match std::env::var(env) {
            Ok(p) if !p.trim().is_empty() => Ok(p.trim().to_owned()),
            _ => bail!("no calendar password: set {env}"),
        }
    }

    pub fn timezone(&self) -> Result<Tz> {
        self.defaults
            .timezone
            .parse()
            .map_err(|e| anyhow::anyhow!("[defaults] timezone {:?}: {e}", self.defaults.timezone))
    }

    /// The keys that are set and do nothing any more: what they chose were messages, pins
    /// and reminders the bot no longer sends (docs/PLENUM-PAGES.md §5). They are still
    /// taken, so that the deployed file starts this version and the one before it alike;
    /// main.rs names them once at the start.
    pub fn retired(&self) -> Vec<String> {
        let mut keys = Vec::new();
        let mut note = |set: bool, key: String| {
            if set {
                keys.push(key);
            }
        };
        note(
            self.defaults.remind_minutes.is_some(),
            "[defaults] remind_minutes".to_owned(),
        );
        for p in &self.plenums {
            let key = format!("[[plenum]] {} remind_minutes", p.key);
            note(p.remind_minutes.is_some(), key);
        }
        note(self.pages.messages.is_some(), "[pages] messages".to_owned());
        for (key, pages) in &self.pages.plenum {
            note(
                pages.messages.is_some(),
                format!("[pages.plenum.{key}] messages"),
            );
        }
        let m = &self.minutes;
        note(m.nudge_days.is_some(), "[minutes] nudge_days".to_owned());
        note(m.pin.is_some(), "[minutes] pin".to_owned());
        note(m.template.is_some(), "[minutes] template".to_owned());
        keys
    }

    /// Every plenum checked and completed with the defaults.
    pub fn plenums(&self) -> Result<Vec<Plenum>> {
        if self.plenums.is_empty() {
            bail!("no [[plenum]] in the config");
        }
        let mut keys = HashSet::new();
        let mut titles = HashSet::new();
        let mut calendars = HashSet::new();
        let mut out = Vec::new();
        // The house plenum's group (who lives here): what the other plenums' groups require.
        let house_groups: BTreeSet<&str> = self
            .plenums
            .iter()
            .filter(|p| p.access == Access::House)
            .filter_map(|p| trimmed(&p.group))
            .collect();
        for p in &self.plenums {
            let at = format!("[[plenum]] {:?}", p.key);
            if p.key.is_empty()
                || !p
                    .key
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            {
                bail!("{at}: key must be lowercase letters, digits and '-'");
            }
            if !keys.insert(p.key.clone()) {
                bail!("{at}: key used twice");
            }
            if p.name.trim().is_empty() || p.collection.trim().is_empty() {
                bail!("{at}: name and collection must not be empty");
            }
            // Titles are how the bot finds its documents again: two plenums with one name
            // in one collection would share their template and their decisions.
            if p.group.is_some() && self.directory.is_none() {
                bail!("{at}: a group needs [directory] (where the bot reads who is in it)");
            }
            if !titles.insert((
                p.collection.trim().to_lowercase(),
                p.name.trim().to_lowercase(),
            )) {
                bail!("{at}: another plenum has the same name in the same collection");
            }
            let room = mxbot_common::rooms::parse_room_id(&format!("{at} room"), &p.room)?;
            let calendar = p
                .calendar
                .clone()
                .unwrap_or_else(|| format!("plenum-{}", p.key));
            if calendar.is_empty()
                || !calendar
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            {
                bail!("{at}: calendar must be lowercase letters, digits and '-'");
            }
            if !calendars.insert(calendar.clone()) {
                bail!("{at}: another plenum has the calendar {calendar}");
            }
            let duration = p.duration_minutes.unwrap_or(self.defaults.duration_minutes);
            if duration == 0 {
                bail!("{at}: duration_minutes must be more than 0");
            }
            let group = trimmed(&p.group).map(str::to_owned);
            if p.access != Access::House && group.is_none() {
                bail!("{at}: access members or private needs a group (who writes in it)");
            }
            let require_group = match (&p.require_group, &group) {
                (Some(r), None) if !r.trim().is_empty() => {
                    bail!("{at}: require_group needs a group")
                }
                (_, None) => None,
                (Some(r), Some(_)) => Some(r.trim()).filter(|r| !r.is_empty()),
                (None, Some(_)) if p.access == Access::House => None,
                (None, Some(_)) => match house_groups.len() {
                    0 => None,
                    1 => house_groups.first().copied(),
                    _ => bail!(
                        "{at}: the house plenums have several groups ({}): set require_group",
                        house_groups.iter().copied().collect::<Vec<_>>().join(", ")
                    ),
                },
            }
            .filter(|r| group.as_deref() != Some(*r))
            .map(str::to_owned);
            let organizers = p
                .organizers
                .iter()
                .map(|u| {
                    OwnedUserId::try_from(u.as_str())
                        .with_context(|| format!("{at} organizers: {u:?} is no Matrix ID"))
                })
                .collect::<Result<_>>()?;
            out.push(Plenum {
                key: p.key.clone(),
                name: p.name.trim().to_owned(),
                room,
                collection: p.collection.trim().to_owned(),
                calendar,
                prepare_days: p.prepare_days.unwrap_or(self.defaults.prepare_days),
                duration_minutes: duration,
                close_after_hours: p
                    .close_after_hours
                    .unwrap_or(self.defaults.close_after_hours),
                organizers,
                group,
                require_group,
                manage_room: p.manage_room,
                access: p.access,
                publication: p.publication.unwrap_or(self.defaults.publication),
                room_settings: (self.pages.plenum.get(&p.key))
                    .and_then(|o| o.room_settings)
                    .unwrap_or(self.pages.room_settings),
                page_after_days: (self.pages.plenum.get(&p.key))
                    .and_then(|o| o.page_after_days)
                    .or(self.pages.page_after_days),
                decision_summary: (self.pages.plenum.get(&p.key))
                    .is_some_and(|o| o.decision_summary),
            });
            let last = out.last().expect("pushed");
            if !(1..=PREPARE_DAYS_MAX).contains(&last.prepare_days) {
                bail!("{at}: prepare_days is 1 to {PREPARE_DAYS_MAX}");
            }
            if last
                .page_after_days
                .is_some_and(|d| d > PAGE_AFTER_DAYS_MAX)
            {
                bail!("{at}: page_after_days is 0 to {PAGE_AFTER_DAYS_MAX}");
            }
        }
        if let Some(unknown) =
            (self.pages.plenum.keys()).find(|k| !out.iter().any(|p| &p.key == *k))
        {
            bail!("[pages.plenum.{unknown}]: there is no plenum with that key");
        }
        Ok(out)
    }

    pub fn public_url(&self) -> String {
        self.outline
            .public_url
            .clone()
            .unwrap_or_else(|| self.outline.url.clone())
            .trim_end_matches('/')
            .to_owned()
    }
}

/// The groups of the house plenums (access `house`): who lives here. One of them existing
/// with nobody in it is a broken directory: no room changes then.
pub fn house_groups(plenums: &[Plenum]) -> BTreeSet<String> {
    plenums
        .iter()
        .filter(|p| p.access == Access::House)
        .filter_map(|p| p.group.clone())
        .collect()
}

/// The wiki's house group ([`crate::outline::Outline::with_house_group`], 2026-10-31): the one
/// house plenum's group, which gets in Outline what everyone in the workspace got before. None
/// without a house plenum with a group; several are an error (which one is the house?), at
/// startup: a config with house plenums of different groups, valid before 2026-10-31 when each
/// other plenum sets its `require_group`, is refused since (README "The house group").
pub fn wiki_house_group(plenums: &[Plenum]) -> Result<Option<String>> {
    let groups = house_groups(plenums);
    if groups.len() > 1 {
        let keys: Vec<&str> = plenums
            .iter()
            .filter(|p| p.access == Access::House && p.group.is_some())
            .map(|p| p.key.as_str())
            .collect();
        bail!(
            "the plenums with access house ({}) have different groups ({}), but the wiki has \
             one house group (it gets what everyone in the workspace had, outline.rs): give \
             them the same group, or all but one access members",
            keys.join(", "),
            groups.into_iter().collect::<Vec<_>>().join(", ")
        );
    }
    Ok(groups.into_iter().next())
}

/// Every directory group the plenums read: their own and the ones these require.
pub fn directory_groups(plenums: &[Plenum]) -> BTreeSet<String> {
    plenums
        .iter()
        .flat_map(|p| p.group.iter().chain(p.require_group.iter()))
        .cloned()
        .collect()
}

/// The groups whose people the bot serves: [`directory_groups`] and `[members]
/// subtenant_groups` (a subtenant may be in their group alone before their kitchen's is added).
/// Who is in one may link accounts (`!link`) and write to the bot, and the members' rooms are
/// for them. One list for both, so nobody is a member to one and a stranger to the other.
pub fn managed_groups(plenums: &[Plenum], subtenant_groups: &[String]) -> BTreeSet<String> {
    let mut groups = directory_groups(plenums);
    groups.extend(subtenant_groups.iter().cloned());
    groups
}

/// Who lives here: the [`house_groups`] and `[members] subtenant_groups`. Someone in none of
/// them (moved out to former-residents, their user still active) does not live here any more.
pub fn living_groups(plenums: &[Plenum], subtenant_groups: &[String]) -> BTreeSet<String> {
    let mut groups = house_groups(plenums);
    groups.extend(subtenant_groups.iter().cloned());
    groups
}

fn trimmed(group: &Option<String>) -> Option<&str> {
    group.as_deref().map(str::trim).filter(|g| !g.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = r#"
[matrix]
homeserver = "https://matrix.example.org"
user_id = "@plenum-bot:example.org"
device_id = "PLENUM"

[security]
allowed_inviters = []
allowed_rooms = []

[outline]
url = "http://outline:3000"
public_url = "https://wiki.example.org/"
api_key = "ol_api_test"

[calendar]
url = "https://cloud.example.org/remote.php/dav/calendars/plenum-bot/"
username = "plenum-bot"
readers = ["calendar-bot"]
"#;

    fn parse(extra: &str) -> Config {
        toml::from_str(&format!("{BASE}{extra}")).unwrap()
    }

    #[test]
    fn what_goes_into_the_chat_is_full_unless_the_config_says_otherwise() {
        let plenum = |key: &str, extra: &str| {
            format!(
                "[[plenum]]\nkey = \"{key}\"\nname = \"{key}\"\nroom = \"!{key}:example.org\"\n\
                 collection = \"{key}\"\n{extra}\n"
            )
        };
        let c = parse(&format!(
            "{}{}",
            plenum("house", ""),
            plenum("finance", "publication = \"confidential\"")
        ));
        let ps = c.plenums().unwrap();
        assert_eq!(ps[0].publication, Publication::Full, "as before");
        assert_eq!(ps[1].publication, Publication::Confidential);
        let c = parse(&format!(
            "[defaults]\npublication = \"link\"\n{}",
            plenum("house", "")
        ));
        assert_eq!(c.plenums().unwrap()[0].publication, Publication::Link);
        let wrong = format!("{BASE}{}", plenum("house", "publication = \"secret\""));
        assert!(toml::from_str::<Config>(&wrong).is_err());
        assert!(
            Publication::Full < Publication::Link && Publication::Link < Publication::Confidential
        );
    }

    #[test]
    fn the_result_box_is_off_unless_a_plenum_has_it_switched_on() {
        let plenum = |key: &str| {
            format!(
                "[[plenum]]\nkey = \"{key}\"\nname = \"{key}\"\nroom = \"!{key}:example.org\"\n\
                 collection = \"{key}\"\n"
            )
        };
        let both = format!("{}{}", plenum("house"), plenum("kitchen"));
        let on = |c: &Config| -> Vec<bool> {
            (c.plenums().unwrap().iter())
                .map(|p| p.decision_summary)
                .collect()
        };
        assert_eq!(on(&parse(&both)), [false, false], "as before");
        let c = parse(&format!(
            "{both}[pages.plenum.house]\ndecision_summary = true\n"
        ));
        assert_eq!(on(&c), [true, false]);
        // beside a plenum's other page settings, and switched off in words
        let c = parse(&format!(
            "{both}[pages.plenum.house]\npage_after_days = 2\ndecision_summary = true\n\
             [pages.plenum.kitchen]\ndecision_summary = false\n"
        ));
        assert_eq!(on(&c), [true, false]);
        // not a setting of the house's as a whole, not for a plenum there is none of, and
        // nothing but yes or no
        for wrong in [
            "[pages]\ndecision_summary = true\n",
            "[pages.plenum.house]\ndecision_summary = \"house\"\n",
            "[pages.plenum.house]\ndecision_summaries = true\n",
        ] {
            let text = format!("{BASE}{both}{wrong}");
            assert!(toml::from_str::<Config>(&text).is_err(), "{wrong}");
        }
        let c = parse(&format!(
            "{both}[pages.plenum.garden]\ndecision_summary = true\n"
        ));
        assert!(c.plenums().is_err());
    }

    #[test]
    fn the_example_config_is_accepted() {
        let c: Config = toml::from_str(include_str!("../config.example.toml")).unwrap();
        assert_eq!(c.plenums().unwrap().len(), 2);
        c.timezone().unwrap();
        c.members.check().unwrap();
        c.minutes.check().unwrap();
        assert!(!c.minutes.from_chat, "off unless switched on");
        assert!(c.topics.pin_reaction);
        assert!(c.pdf.is_none(), "the example has no [pdf] any more");
    }

    /// The bot makes no PDFs; a file that still has the table (the deployed one says
    /// `enabled = false` for the image from before) is taken all the same.
    #[test]
    fn a_config_that_still_has_a_pdf_table_is_accepted() {
        let plenum = "[[plenum]]\nkey = \"house\"\nname = \"House plenum\"\n\
                      room = \"!house:example.org\"\ncollection = \"House plenum\"\n";
        assert!(parse(plenum).pdf.is_none(), "no table, no warning");
        for table in [
            "[pdf]\nenabled = false\n",
            "[pdf]\nenabled = true\nfont_dir = \"/usr/share/fonts/truetype/dejavu\"\npost_to_room = true\n",
            "[pdf]\n",
            "[pdf]\nsomething_else = 1\n",
        ] {
            let c = parse(&format!("{table}{plenum}"));
            assert!(c.pdf.is_some(), "{table}");
            assert_eq!(c.plenums().unwrap().len(), 1, "{table}");
        }
        // the other tables still refuse what they do not know
        let wrong = format!("{BASE}[defaults]\npdf = true\n{plenum}");
        assert!(toml::from_str::<Config>(&wrong).is_err());
    }

    /// As the bot is started in production: the file read by `load_toml` with
    /// `MXBOT_STRICT_CONFIG` set, which refuses every key the config does not read (a field
    /// that only skips its value counts as not read). In a process of its own, the variable
    /// being the process's: this test starts itself once more with it set.
    #[test]
    fn a_config_that_still_has_a_pdf_table_starts_under_strict_config() {
        const CHILD: &str = "PLENUM_TEST_STRICT_CONFIG_DIR";
        let plenum = "[[plenum]]\nkey = \"house\"\nname = \"House plenum\"\n\
                      room = \"!house:example.org\"\ncollection = \"House plenum\"\n";
        let tables = [
            ("off", "[pdf]\nenabled = false\n"),
            (
                "old",
                "[pdf]\nenabled = true\nfont_dir = \"/usr/share/fonts\"\npost_to_room = true\n",
            ),
            ("empty", "[pdf]\n"),
        ];
        if let Ok(dir) = std::env::var(CHILD) {
            assert!(std::env::var(mxbot_common::config::STRICT_CONFIG_ENV).is_ok());
            let load = |name: &str| {
                let path = std::path::Path::new(&dir).join(format!("{name}.toml"));
                mxbot_common::config::load_toml::<Config>(&path)
            };
            for (name, _) in tables {
                let c = load(name).unwrap_or_else(|e| panic!("{name}: {e:#}"));
                assert!(c.pdf.is_some(), "{name}");
            }
            // (strict it is: a table nobody reads stops the start)
            let e = load("typo").err().expect("refused").to_string();
            assert!(e.contains("unknown keys: pdfs"), "{e}");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        for (name, table) in tables {
            let file = dir.path().join(format!("{name}.toml"));
            std::fs::write(file, format!("{BASE}{table}{plenum}")).unwrap();
        }
        let typo = format!("{BASE}[pdfs]\nenabled = false\n{plenum}");
        std::fs::write(dir.path().join("typo.toml"), typo).unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "config::tests::a_config_that_still_has_a_pdf_table_starts_under_strict_config",
            ])
            .env(mxbot_common::config::STRICT_CONFIG_ENV, "1")
            .env(CHILD, dir.path())
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && said.contains("1 passed"), "{said}");
    }

    #[test]
    fn minutes_from_the_chat_are_off_by_default_and_checked() {
        let plenum = "[[plenum]]\nkey = \"house\"\nname = \"House plenum\"\n\
                      room = \"!house:example.org\"\ncollection = \"House plenum\"\n";
        let c = parse(plenum);
        let m = &c.minutes;
        assert!(!m.from_chat);
        assert_eq!(m.wait_days, 7);
        let c = parse(&format!(
            "[minutes]\nfrom_chat = true\nwait_days = 0\n{plenum}"
        ));
        assert!(c.minutes.from_chat);
        c.minutes.check().unwrap();
        let c = parse(&format!("[minutes]\nwait_days = 31\n{plenum}"));
        assert!(c.minutes.check().is_err());
        let wrong = format!("{BASE}[minutes]\nfrom_chats = true\n{plenum}");
        assert!(
            toml::from_str::<Config>(&wrong).is_err(),
            "unknown keys refused"
        );
    }

    #[test]
    fn a_pin_is_a_topic_unless_switched_off() {
        let plenum = "[[plenum]]\nkey = \"house\"\nname = \"House plenum\"\n\
                      room = \"!house:example.org\"\ncollection = \"House plenum\"\n";
        assert!(parse(plenum).topics.pin_reaction);
        let off = parse(&format!("[topics]\npin_reaction = false\n{plenum}"));
        assert!(!off.topics.pin_reaction);
        let wrong = format!("{BASE}[topics]\npin = false\n{plenum}");
        assert!(
            toml::from_str::<Config>(&wrong).is_err(),
            "unknown keys refused"
        );
    }

    #[test]
    fn plenums_get_the_defaults_and_keep_their_own_values() {
        let c = parse(
            r#"
[defaults]
prepare_days = 5

[[plenum]]
key = "house"
name = "House plenum"
room = "!house:example.org"
collection = "House plenum"

[[plenum]]
key = "kitchen-floor-1"
name = "Kitchen plenum 1st floor"
room = "!kitchen:example.org"
collection = "Kitchens"
prepare_days = 1
organizers = ["@anna:example.org"]
"#,
        );
        let ps = c.plenums().unwrap();
        assert_eq!(ps[0].prepare_days, 5);
        assert_eq!(ps[1].prepare_days, 1);
        assert_eq!(
            (ps[0].calendar.as_str(), ps[1].calendar.as_str()),
            ("plenum-house", "plenum-kitchen-floor-1")
        );
        assert_eq!(c.calendar.house_group, "residents");
        assert_eq!(
            (c.calendar.password_env.as_str(), c.calendar.refresh_minutes),
            ("CALDAV_PASSWORD", 5)
        );
        assert_eq!(ps[1].organizers.len(), 1);
        assert_eq!(ps[1].template_title(), "Kitchen plenum 1st floor: Template");
        assert_eq!(c.public_url(), "https://wiki.example.org");
        assert_eq!(ps[0].access, Access::House);
        assert!(ps[0].group.is_none());
        assert!(c.members.enabled && c.directory.is_none());
    }

    #[test]
    fn a_group_plenum_with_the_directory_and_its_feeds() {
        let c = parse(
            r#"
[directory]
url = "http://directory:8080"

[members]
keep = ["@calendar-bot:example.org"]

[[plenum]]
key = "kitchen-floor-1"
name = "Kitchen plenum 1st floor"
room = "!k1:example.org"
collection = "Kitchen 1st floor"
group = "kitchen-floor-1"
access = "members"
"#,
        );
        let ps = c.plenums().unwrap();
        assert_eq!(ps[0].group.as_deref(), Some("kitchen-floor-1"));
        assert_eq!(ps[0].access, Access::Members);
        assert_eq!(ps[0].overview_title(), "Kitchen plenum 1st floor: Overview");
        let d = c.directory.as_ref().unwrap();
        assert_eq!(
            (d.url.as_str(), d.token_env.as_str(), d.refresh_minutes),
            ("http://directory:8080", "DIRECTORY_TOKEN", 15)
        );
        assert_eq!(c.members.keep.len(), 1);
        c.members.check().unwrap();
        // the provider's flow is gone: its keys are refused
        for gone in ["ask_to_choose = true", "choose_url = 'https://x/'"] {
            assert!(toml::from_str::<MembersConfig>(gone).is_err(), "{gone}");
        }
        let m = &c.members;
        // the handover: a week after joining, a month at most, unless the config says else
        assert_eq!(m.grace(), Grace::default());
        let grace = |extra: &str| -> Result<Grace> {
            let m: MembersConfig = toml::from_str(extra).unwrap();
            m.check().map(|()| m.grace())
        };
        assert_eq!(
            grace("handover_days = 3\nhandover_max_days = 3").unwrap(),
            Grace {
                after_join: chrono::Duration::days(3),
                max: chrono::Duration::days(3)
            }
        );
        assert!(grace("handover_days = 0").is_err());
        assert!(grace("handover_max_days = 0").is_err());
        assert!(grace("handover_days = 14\nhandover_max_days = 10").is_err());
        // a year at most: more digits than meant would reach past any date
        assert!(grace("handover_days = 365\nhandover_max_days = 365").is_ok());
        assert!(grace("handover_max_days = 366").is_err());
        assert!(grace("handover_days = 4294967295\nhandover_max_days = 4294967295").is_err());
    }

    #[test]
    fn subtenant_groups_and_stay_reminders_default_off_and_are_checked() {
        let m = MembersConfig::default();
        assert!(m.subtenant_groups().is_empty());
        assert_eq!(m.stay_reminder_days, 14);
        m.check().unwrap();
        let members = |extra: &str| -> MembersConfig { toml::from_str(extra).unwrap() };
        let m = members("subtenant_groups = [' subtenants', 'lodgers', 'subtenants']");
        m.check().unwrap();
        assert_eq!(m.subtenant_groups(), ["lodgers", "subtenants"]);
        assert!(members("subtenant_groups = ['']").check().is_err());
        // 1 to 365 days before
        for ok in [1, 14, 365] {
            members(&format!("stay_reminder_days = {ok}"))
                .check()
                .unwrap();
        }
        for bad in [0u64, 366, 4_294_967_295] {
            assert!(
                members(&format!("stay_reminder_days = {bad}"))
                    .check()
                    .is_err(),
                "{bad}"
            );
        }
        assert!(toml::from_str::<MembersConfig>("stay_reminder_days = -1").is_err());
        assert!(toml::from_str::<MembersConfig>("subtenant_group = ['x']").is_err());
    }

    const DIRECTORY: &str = "[directory]\nurl = 'http://directory:8080'\n";

    fn grouped(key: &str, extra: &str) -> String {
        format!(
            "[[plenum]]\nkey = '{key}'\nname = '{key}'\nroom = '!{key}:x'\ncollection = '{key}'\n{extra}\n"
        )
    }

    #[test]
    fn a_plenums_room_is_managed_unless_it_says_no() {
        let c = parse(&format!(
            "{DIRECTORY}{}{}",
            grouped("house", "group = 'residents'\nmanage_room = false"),
            grouped("finance", "group = 'finance'\naccess = 'private'"),
        ));
        let ps = c.plenums().unwrap();
        let managed: Vec<bool> = ps.iter().map(|p| p.manage_room).collect();
        assert_eq!(managed, [false, true]);
        // its group is still read: the wiki's editors and who may write to the bot follow it
        assert!(directory_groups(&ps).contains("residents"));
    }

    #[test]
    fn the_team_groups_require_the_house_plenums_group() {
        // as house-infra renders it: the house (access house, residents), kitchens, finance
        let c = parse(&format!(
            "{DIRECTORY}{}{}{}{}",
            grouped("house", "group = 'residents'\naccess = 'house'"),
            grouped(
                "kitchen-floor-1",
                "group = 'kitchen-floor-1'\naccess = 'members'"
            ),
            grouped("finance", "group = 'finance'\naccess = 'private'"),
            grouped("open", ""),
        ));
        let ps = c.plenums().unwrap();
        let req: Vec<Option<&str>> = ps.iter().map(|p| p.require_group.as_deref()).collect();
        assert_eq!(req, [None, Some("residents"), Some("residents"), None]);
        assert_eq!(
            directory_groups(&ps),
            ["residents", "kitchen-floor-1", "finance"]
                .map(String::from)
                .into()
        );
        assert_eq!(house_groups(&ps), ["residents".to_owned()].into());
        // with the subtenants: the groups the bot serves, and who lives here
        let subtenants = ["subtenants".to_owned()];
        assert_eq!(
            managed_groups(&ps, &subtenants),
            ["residents", "kitchen-floor-1", "finance", "subtenants"]
                .map(String::from)
                .into()
        );
        assert_eq!(managed_groups(&ps, &[]), directory_groups(&ps));
        assert_eq!(
            living_groups(&ps, &subtenants),
            ["residents", "subtenants"].map(String::from).into()
        );
        assert_eq!(wiki_house_group(&ps).unwrap().as_deref(), Some("residents"));
        // no house plenum with a group: none; two house groups: which one?
        assert_eq!(wiki_house_group(&ps[1..]).unwrap(), None);
        let mut two = ps.clone();
        two[3].group = Some("others".into());
        let e = wiki_house_group(&two).unwrap_err().to_string();
        assert!(
            e.contains("(house, open) have different groups (others, residents)")
                && e.contains("give them the same group, or all but one access members"),
            "{e}"
        );

        // explicit: another group, or "" for no such rule
        let c = parse(&format!(
            "{DIRECTORY}{}{}{}",
            grouped("house", "group = 'residents'"),
            grouped(
                "a",
                "group = 'a'\naccess = 'members'\nrequire_group = 'guests'"
            ),
            grouped("b", "group = 'b'\naccess = 'members'\nrequire_group = ''"),
        ));
        let req: Vec<Option<String>> = c
            .plenums()
            .unwrap()
            .into_iter()
            .map(|p| p.require_group)
            .collect();
        assert_eq!(req, [None, Some("guests".into()), None]);

        // no house plenum with a group: no rule
        let c = parse(&format!(
            "{DIRECTORY}{}",
            grouped("a", "group = 'a'\naccess = 'members'")
        ));
        assert!(c.plenums().unwrap()[0].require_group.is_none());
        // its own group is no rule either
        let c = parse(&format!(
            "{DIRECTORY}{}{}",
            grouped("house", "group = 'residents'"),
            grouped("all", "group = 'residents'\naccess = 'members'"),
        ));
        assert!(c.plenums().unwrap()[1].require_group.is_none());

        // two house plenums with different groups: which one is meant must be said
        let two = |extra: &str| {
            parse(&format!(
                "{DIRECTORY}{}{}{}",
                grouped("house", "group = 'residents'"),
                grouped("work", "group = 'workers'"),
                grouped("a", &format!("group = 'a'\naccess = 'members'{extra}")),
            ))
            .plenums()
        };
        assert!(two("").is_err());
        assert_eq!(
            two("\nrequire_group = 'residents'").unwrap()[2]
                .require_group
                .as_deref(),
            Some("residents")
        );
        // a rule without a group of its own
        assert!(parse(&format!(
            "{DIRECTORY}{}",
            grouped("a", "require_group = 'residents'")
        ))
        .plenums()
        .is_err());
    }

    #[test]
    fn a_closed_collection_needs_a_group_and_a_group_the_directory() {
        let one = |body: &str| {
            parse(&format!(
                "[[plenum]]\nkey = 'f'\nname = 'F'\nroom = '!r:x'\ncollection = 'C'\n{body}"
            ))
            .plenums()
        };
        assert!(one("access = 'private'").is_err());
        assert!(one("access = 'members'").is_err());
        assert!(one("group = 'finance'").is_err()); // no [directory]
        assert!(toml::from_str::<Config>(&format!("{BASE}[[plenum]]\nkey = 'f'\nname = 'F'\nroom = '!r:x'\ncollection = 'C'\naccess = 'secret'")).is_err());
    }

    #[test]
    fn broken_plenum_tables_are_refused() {
        let one = |body: &str| parse(&format!("[[plenum]]\n{body}")).plenums();
        assert!(one("key = 'House'\nname = 'H'\nroom = '!r:x'\ncollection = 'C'").is_err());
        assert!(one("key = 'house'\nname = 'H'\nroom = 'house'\ncollection = 'C'").is_err());
        assert!(one(
            "key = 'house'\nname = 'H'\nroom = '!r:x'\ncollection = 'C'\norganizers = ['anna']"
        )
        .is_err());
        assert!(one(
            "key = 'house'\nname = 'H'\nroom = '!r:x'\ncollection = 'C'\nduration_minutes = 0"
        )
        .is_err());
        let twice = parse(
            "[[plenum]]\nkey = 'a'\nname = 'H'\nroom = '!r:x'\ncollection = 'C'\n\
             [[plenum]]\nkey = 'b'\nname = 'h'\nroom = '!s:x'\ncollection = 'c'",
        );
        assert!(twice.plenums().is_err());
        assert!(parse("").plenums().is_err());
        assert!(toml::from_str::<Config>(&format!(
            "{BASE}[[plenum]]\nkey = 'a'\nname = 'H'\nroom = '!r:x'\ncollection = 'C'\ntypo = 1"
        ))
        .is_err());
        // two plenums on one calendar, a calendar name that is no URL part, a leftover rule
        let shared = parse(
            "[[plenum]]\nkey = 'a'\nname = 'A'\nroom = '!r:x'\ncollection = 'C'\ncalendar = 'cal'\n\
             [[plenum]]\nkey = 'b'\nname = 'B'\nroom = '!s:x'\ncollection = 'C'\ncalendar = 'cal'",
        );
        assert!(shared.plenums().is_err());
        assert!(one(
            "key = 'a'\nname = 'A'\nroom = '!r:x'\ncollection = 'C'\ncalendar = 'House Plenum'"
        )
        .is_err());
        assert!(toml::from_str::<Config>(&format!(
            "{BASE}[[plenum]]\nkey = 'a'\nname = 'H'\nroom = '!r:x'\ncollection = 'C'\nrecurrence = {{ kind = 'weekly' }}"
        ))
        .is_err());
    }
}

/// A rendered config from house-infra (`PLENUM_CONFIG_FILE=… cargo test -- --ignored`).
#[cfg(test)]
mod rendered {
    #[test]
    #[ignore = "needs PLENUM_CONFIG_FILE"]
    fn a_rendered_config_is_accepted() {
        let path = std::env::var("PLENUM_CONFIG_FILE").expect("PLENUM_CONFIG_FILE");
        let c: super::Config =
            mxbot_common::config::load_toml(std::path::Path::new(&path)).unwrap();
        let ps = c.plenums().unwrap();
        c.timezone().unwrap();
        for p in &ps {
            println!(
                "{} {} {:?} {:?} {:?}",
                p.key, p.calendar, p.prepare_days, p.group, p.require_group
            );
        }
    }
}
