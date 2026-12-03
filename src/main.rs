//! 📋 plenum-bot: plenum protocols in Outline.
//!
//! Before every meeting of a plenum it creates the protocol from the plenum's template in
//! Outline and posts the link in the plenum's room; `!top` from the chat (also as a reply to
//! a message) lands on the agenda. After the meeting it copies the decisions into the
//! plenum's decision list and posts a summary; open tasks come along to the next
//! protocol. Several plenums (the house, the kitchens, the finance group), each with its
//! own room, area in the wiki and Nextcloud calendar. The calendar is where the dates are
//! (made, moved, cancelled, repeated there); the bot reads it over CalDAV and follows it. A
//! plenum with a directory group keeps its room's members and its wiki editors in line with
//! the group (the person's chosen account is invited), and answers `!link` in a direct chat
//! from an account on another server (the code that links it to a house user); an account a
//! person names in the identity provider's flow gets an invitation and that code without
//! `!link` (`link_delivery`).

// tokio's test clock (`test-util`, a dev-dependency feature, which a build of all targets turns
// on for the bot too) nests the bot's futures deeper than the compiler's default layout depth.
#![recursion_limit = "256"]

mod calendar;
mod commands;
mod config;
mod engine;
mod former;
mod html;
#[cfg(test)]
mod inbound_tests;
mod link_delivery;
mod linking;
mod membership;
mod merge;
mod minutes;
mod outline;
mod page;
#[cfg(test)]
mod pin_tests;
mod plenum_settings;
#[cfg(test)]
mod private_chat_tests;
mod protocol;
mod record;
mod schedule;
mod state;
mod stay;

use std::{
    collections::HashSet,
    sync::Arc,
    time::{Duration, SystemTime},
};

use mxbot_common::directory::{self, Directory, Snapshot};

use anyhow::{Context, Result};
use mxbot_common::{
    admin::Admins,
    command::{Commands, Spec},
    dispatch::{
        self, Call, Edit, Event, InboundBuilder, Kind, Original, Outcome, Reaction, Read,
        Redaction, Rooms, Said,
    },
    format::{Message, Text},
    live::{Edited, Given, Live, View},
    matrix_sdk::{
        room::RoomMember,
        ruma::{
            api::error::ErrorKind,
            events::{
                room::message::{
                    MessageFormat, MessageType, OriginalSyncRoomMessageEvent, Relation,
                    RoomMessageEventContent,
                },
                AnySyncMessageLikeEvent, AnySyncTimelineEvent, SyncMessageLikeEvent,
            },
            EventId, OwnedEventId, OwnedRoomAliasId, OwnedRoomId, OwnedUserId, RoomAliasId, RoomId,
            UserId,
        },
        Client, Room, RoomMemberships, RoomState,
    },
    outbox::memory::MemoryStore,
    pins::{self, PinOutcome, Pins},
    private,
    send::{self, SendKey},
    supervise::{supervise_ticking, Alive},
    Bot,
};
use tracing::{error, info, warn};

use crate::{
    commands::Command,
    engine::{Chat, ChatMessage, Engine, Notice, Origin, Scope, Sender},
    link_delivery::LinkChat,
    linking::LinkDesk,
    membership::Member,
    outline::Outline,
    state::State,
};

/// A message from Markdown (raw HTML in it, from a protocol, is shown as text); nobody is
/// pinged but `users`. The Markdown is the engine's: it makes the values it puts in safe
/// (`minutes::literal`) where they come from people.
fn message(markdown: &str, users: &[OwnedUserId]) -> Message {
    mention_all(
        Message::markdown(Text::new().trusted_markup(markdown)),
        users,
    )
}

fn mention_all(message: Message, users: &[OwnedUserId]) -> Message {
    users
        .iter()
        .fold(message, |message, user| message.mention(user))
}

/// [`message`], but the chat template as plain text: it keeps its lines when it is shown, and a
/// line followed by a lone `-` stays a line (as Markdown it would be a heading); its body, which
/// a phone copies, is the same either way.
fn message_for(markdown: &str, users: &[OwnedUserId], notice: Notice) -> Message {
    if notice == Notice::Template {
        mention_all(Message::plain(markdown), users)
    } else {
        message(markdown, users)
    }
}

/// The edit of the bot's message `event` to `markdown` as live sends it for [`Chat::edit`]
/// (`View::new(message(markdown, &[]))`): nobody is pinged by it. For the test that pins it.
#[cfg(test)]
fn edit_message(markdown: &str, event: OwnedEventId) -> Message {
    message(markdown, &[]).edit(&event, mxbot_common::format::Notify::Nobody)
}

/// A reply in the thread `thread`, quoting `event`, pinging nobody.
fn reply_message(markdown: &str, thread: OwnedEventId, event: OwnedEventId) -> Message {
    message(markdown, &[]).thread_reply(&thread, &event)
}

/// Matrix behind [`Chat`].
struct MatrixChat {
    client: Client,
    /// The bot's admins (configured and from `admin_groups`): whose direct chats get the admin
    /// notices.
    admins: Admins,
    /// Who edits the bot's messages ([`Chat::edit`]).
    edits: Live<Given, MemoryStore>,
    /// The private chats with people: the bot keeps none, it finds them among their direct
    /// chats ([`Chat::message_person`], [`LinkChat`]).
    chats: private::Chats<private::NoBook>,
}

impl MatrixChat {
    /// `privacy`: the bot's one verdict on private chats ([`mxbot_common::Bot::privacy`]).
    fn new(client: Client, admins: Admins, privacy: private::Verdicts) -> Self {
        Self {
            edits: Live::given("message edits", client.clone()),
            chats: private::Chats::new(client.clone(), privacy, private::NoBook)
                .finding_direct_chats(),
            client,
            admins,
        }
    }

    fn room(&self, room: &RoomId) -> Result<Room> {
        self.client
            .get_room(room)
            .filter(|r| r.state() == RoomState::Joined)
            .with_context(|| format!("not in room {room} (make matrix-rooms joins it)"))
    }

    /// `user`'s private chat with the bot: theirs when it is private now, or one that waits for
    /// them to join (no second one beside it), else a new one inviting them; `None` while the server cannot say whether theirs is private (nothing
    /// opened).
    async fn private_chat(&self, user: &UserId) -> Result<Option<Room>> {
        Ok(match self.chats.open(user).await? {
            private::Opened::Existing(room)
            | private::Opened::Reinvited(room)
            | private::Opened::Waiting(room)
            | private::Opened::Created(room) => Some(room),
            private::Opened::Unsure => None,
        })
    }

    /// Send with a transaction ID made from `key` and the room (stable across restarts).
    async fn send_keyed(&self, room: &Room, markdown: &str, key: &str) -> Result<()> {
        // the ID as before: txn_for("{key}:{room}")
        let txn = mxbot_common::send::txn_for(&format!("{key}:{}", room.room_id()));
        send::post(room, &message(markdown, &[]), &SendKey::stored(txn)).await?;
        Ok(())
    }
}

fn is_admin(m: &RoomMember) -> bool {
    use mxbot_common::matrix_sdk::ruma::events::room::power_levels::UserPowerLevel;
    match m.power_level() {
        UserPowerLevel::Infinite => true,
        UserPowerLevel::Int(level) => i64::from(level) >= 100,
        _ => false,
    }
}

// The engine decides what is sent (`engine::sends`); the notice only says what a message is.
impl Chat for MatrixChat {
    async fn send(&self, room: &RoomId, markdown: &str, notice: Notice, txn: &str) -> Result<()> {
        self.send_mentioning(room, markdown, &[], notice, txn)
            .await
            .map(|_| ())
    }

    async fn send_mentioning(
        &self,
        room: &RoomId,
        markdown: &str,
        users: &[OwnedUserId],
        notice: Notice,
        txn: &str,
    ) -> Result<String> {
        let room = self.room(room)?;
        let content = message_for(markdown, users, notice);
        let event = send::post(&room, &content, &SendKey::stored(txn)).await?;
        Ok(event.to_string())
    }

    async fn post(
        &self,
        room: &RoomId,
        markdown: &str,
        notice: Notice,
        txn: &str,
    ) -> Result<String> {
        let room = self.room(room)?;
        let content = message_for(markdown, &[], notice);
        let event = send::post(&room, &content, &SendKey::stored(txn)).await?;
        Ok(event.to_string())
    }

    async fn edit(&self, room: &RoomId, event: &str, markdown: &str, txn: &str) -> Result<()> {
        let room = self.room(room)?;
        let event = OwnedEventId::try_from(event)?;
        // through live: in order, and not to the text the message shows already; pinging nobody
        // (an edit's default), with the engine's transaction (one per edit it counts)
        let view = View::new(message(markdown, &[])).edit_key(SendKey::stored(txn));
        let at = vec![(room.room_id().to_owned(), event.clone(), view)];
        match self.edits.edit_to(event.as_str(), at).await?.as_slice() {
            [(_, Edited::Out)] => Ok(()),
            other => anyhow::bail!("the edit of {event} did not go out: {other:?}"),
        }
    }

    async fn react(&self, room: &RoomId, event: &str, key: &str, txn: &str) -> Result<String> {
        let room = self.room(room)?;
        let event = OwnedEventId::try_from(event)?;
        let sent = mxbot_common::reaction::react(&room, &event, key, &SendKey::stored(txn)).await?;
        Ok(sent.to_string())
    }

    async fn unreact(&self, room: &RoomId, reaction: &str, txn: &str) -> Result<()> {
        let room = self.room(room)?;
        let reaction = OwnedEventId::try_from(reaction)?;
        mxbot_common::reaction::unreact(&room, &reaction, &SendKey::stored(txn)).await?;
        Ok(())
    }

    async fn reply(
        &self,
        room: &RoomId,
        thread: &str,
        event: &str,
        markdown: &str,
        txn: &str,
    ) -> Result<String> {
        let room = self.room(room)?;
        let content = reply_message(
            markdown,
            OwnedEventId::try_from(thread)?,
            OwnedEventId::try_from(event)?,
        );
        let sent = send::post(&room, &content, &SendKey::stored(txn)).await?;
        Ok(sent.to_string())
    }

    // As cleaning-bot's `pin_weekly_plan`: one state event from the list the server has now
    // (the SDK's pin_event/unpin_event each start from a cached list).
    async fn set_pins(&self, room: &RoomId, pin: Option<&str>, unpin: &[String]) -> Result<bool> {
        let room = self.room(room)?;
        let pin = pin.map(OwnedEventId::try_from).transpose()?;
        // `unpin` are the bot's own pins it knows of; IDs that are no event ID are none of them
        let unpin: Vec<OwnedEventId> = unpin
            .iter()
            .filter_map(|e| OwnedEventId::try_from(e.as_str()).ok())
            .collect();
        let mut change = Pins::new().unpin(unpin.iter().map(|e| &**e));
        if let Some(pin) = &pin {
            change = change.pin(pin);
        }
        Ok(match pins::apply(&room, &change).await? {
            PinOutcome::Unchanged | PinOutcome::Changed(_) => true,
            PinOutcome::Forbidden => false,
        })
    }

    async fn members(&self, room: &RoomId) -> Result<Vec<Member>> {
        let room = self.room(room)?;
        let members = room
            .members(RoomMemberships::JOIN | RoomMemberships::INVITE)
            .await?;
        Ok(members
            .iter()
            .map(|m| Member {
                id: m.user_id().to_owned(),
                admin: is_admin(m),
                joined: *m.membership()
                    == mxbot_common::matrix_sdk::ruma::events::room::member::MembershipState::Join,
            })
            .collect())
    }

    async fn invite(&self, room: &RoomId, user: &UserId) -> Result<()> {
        self.room(room)?.invite_user_by_id(user).await?;
        Ok(())
    }

    async fn remove(&self, room: &RoomId, user: &UserId, reason: &str) -> Result<()> {
        self.room(room)?.kick_user(user, Some(reason)).await?;
        Ok(())
    }

    async fn tell_admins(&self, markdown: &str, key: &str) -> Result<()> {
        // the ID as before: txn_for("{key}:{room}")
        let key = SendKey::made(key);
        send::tell_admins(
            &self.client,
            &self.admins.current(),
            &message(markdown, &[]),
            &key,
        )
        .await?;
        Ok(())
    }

    async fn message_person(&self, user: &UserId, markdown: &str, key: &str) -> Result<()> {
        let Some(room) = self.private_chat(user).await? else {
            return Err(crate::engine::AskAgain.into());
        };
        self.send_keyed(&room, markdown, key).await
    }

    async fn resolve_alias(&self, alias: &str) -> Result<OwnedRoomId> {
        let alias = RoomAliasId::parse(alias).with_context(|| format!("{alias:?} is no alias"))?;
        Ok(self.client.resolve_room_alias(&alias).await?.room_id)
    }
}

impl LinkChat for MatrixChat {
    async fn open(&self, account: &UserId) -> Result<Option<OwnedRoomId>> {
        // an existing chat only when it is private now (the code goes into it)
        Ok(self
            .private_chat(account)
            .await?
            .map(|room| room.room_id().to_owned()))
    }

    async fn joined(&self, room: &RoomId, account: &UserId) -> Result<bool> {
        let Some(room) = self.client.get_room(room) else {
            return Ok(false);
        };
        match self.chats.check(&room, account).await {
            private::Privacy::Private => Ok(true),
            private::Privacy::NotPrivate(_) => Ok(false),
            private::Privacy::Unknown => Err(crate::engine::AskAgain.into()),
        }
    }

    async fn send(&self, room: &RoomId, markdown: &str, key: &str) -> Result<()> {
        let room = self.room(room)?;
        self.send_keyed(&room, markdown, key).await
    }
}

const ADMIN_HELP: &str =
    "For everyone in the plenum rooms: !plenum · !top <topic> (also as a reply to a message) · \
!minutes done · !minutes confidential|link|full [day] · !minutes as a reply (minutes from the \
chat) · !minutes undo · !minutes template · !plenum help. The meetings are in the plenums' Nextcloud calendars. \
Here in the admin chat !plenum shows every plenum, !members the rooms' held removals, the \
running handovers (a member's old account → the one they chose, until when it stays) and the \
stays that end soon or are overdue (the directory's stay_until), and \
!members confirm <plenum key|room> <digest> carries a room's held plan out once (the digest is \
in the notice and in !members). \
From an account on another server, !link <username> in a direct chat gives its link code; an \
account named in the settings (Matrix accounts) is invited and gets it there.";

type PlenumEngine = Engine<Outline, MatrixChat>;

/// Commands older than this (by the server's clock) are history, not orders (the pipeline
/// drops them): long enough for those sent while the bot restarted.
pub(crate) const COMMAND_MAX_AGE: Duration = Duration::from_secs(15 * 60);

/// How old a `!top` may be and still be taken (sent while the bot was away: at its start, or
/// read back from a gap in the sync). It only adds a topic, the ledger takes it once, and its
/// answer names the meeting it went to; a topic not reached is carried on to the next meeting
/// anyway (`open_topics`). A day covers a night's outage; older, an answer would be news to
/// nobody.
pub(crate) const TOP_MAX_AGE: Duration = Duration::from_secs(24 * 3600);

#[tokio::main]
async fn main() -> Result<()> {
    mxbot_common::health::check_if_asked();
    mxbot_common::logging::init("plenum_bot");
    let config: config::Config =
        mxbot_common::config::load_toml(&mxbot_common::config::config_path_from_args())?;
    let plenums = config.plenums()?;
    let tz = config.timezone()?;
    let outline = Outline::new(
        &config.outline.url,
        &config.public_url(),
        &config.api_key()?,
        Duration::from_secs(config.outline.timeout_secs),
    )?
    // nothing in the wiki open to everyone: the house group gets what everyone had
    // (subtenants are wiki members too, house-infra stacks/outline README "Subtenants")
    .with_house_group(config::wiki_house_group(&plenums)?);
    if config.pdf.is_some() {
        // (the table is taken for an image from before: config.rs)
        warn!("[pdf] in the config is no longer used: this version makes no PDFs");
    }
    let keep = config
        .members
        .keep
        .iter()
        .map(|u| {
            u.as_str()
                .try_into()
                .with_context(|| format!("[members] keep: {u:?} is no Matrix ID"))
        })
        .collect::<Result<_>>()?;
    config.members.check()?;
    config.minutes.check()?;
    let nextcloud = calendar::connect(
        &config.calendar.url,
        &config.calendar.username,
        &config.caldav_password()?,
    )?;

    let store_path = mxbot_common::config::store_path_from_env();
    let bot = Bot::builder("plenum-bot", env!("CARGO_PKG_VERSION"))
        .store_path(&store_path)
        .admin_help(ADMIN_HELP)
        .start(&config.matrix, &config.security)
        .await?;

    let state_path = store_path.join("state.json");
    let state = State::load(&state_path).await?;
    let mut engine = Engine::new(
        plenums,
        tz,
        outline,
        MatrixChat::new(
            bot.client.clone(),
            bot.admin.admin_list().clone(),
            bot.privacy(),
        ),
        bot.admin.admin_list().clone(),
        state,
        state_path,
    );
    engine.minutes = config.minutes.clone();
    engine.pin_topics = config.topics.pin_reaction;
    // never removed from a room, and never taken as minutes by themselves
    engine.keep = keep;
    if !config.calendar.web_url.trim().is_empty() {
        engine.calendar_url = Some(config.calendar.web_url.trim().to_owned());
    }
    if config.members.enabled {
        engine.me = Some(bot.user_id.clone());
        engine.ask_to_choose = config.members.ask_to_choose;
        engine.choose_url = config.members.choose_url().map(str::to_owned);
        engine.grace = config.members.grace();
        engine.subtenant_groups = config.members.subtenant_groups();
        engine.stay_reminder_days = config.members.stay_reminder_days;
        if let Some(dir) = &config.directory {
            engine.stale_after = dir.stale_after();
        }
    }
    // `!link`: the codes for linking an account on another server to a house user
    let house_server = config
        .directory
        .as_ref()
        .and_then(|d| d.server_name.clone())
        .unwrap_or_else(|| bot.user_id.server_name().to_string());
    let link_desk = Arc::new(LinkDesk::from_env(
        &house_server,
        config.members.choose_url(),
    ));
    if !link_desk.enabled() {
        info!(
            "!link: no {} set, linking answers that it is not set up",
            linking::KEY_ENV
        );
    }
    // Link requests from the provider's flow: the bot invites the account and sends the code.
    // Direct chats from accounts the directory knows wait for its first read, so one that
    // came while the bot was down is not rejected for want of it.
    let link_requests = match (&config.directory, link_desk.key()) {
        (Some(dir), Some(key)) => match Directory::new(dir, &bot.user_id) {
            Ok(directory) => {
                bot.dm_accounts().wait_for_first_read();
                Some((
                    directory,
                    link_delivery::Desk {
                        key: key.to_vec(),
                        house_server: house_server.clone(),
                        choose_url: config.members.choose_url().map(str::to_owned),
                    },
                ))
            }
            Err(e) => {
                warn!("Link requests: {e:#}; none are served");
                None
            }
        },
        _ => {
            info!(
                "Link requests: no [directory] or no {}, none are served",
                linking::KEY_ENV
            );
            None
        }
    };
    let engine: Arc<PlenumEngine> = Arc::new(engine);
    for p in &engine.plenums {
        info!(plenum = %p.key, name = %p.name, room = %p.room, collection = %p.collection,
              calendar = %p.calendar, group = ?p.group, access = ?p.access, "Plenum");
    }

    let own_room = Arc::new(OwnRoom::of(&bot.user_id));
    inbound(&bot, &engine, &link_desk, &own_room)
        .start()
        .await?;
    info!("Starting sync...");
    bot.initial_sync().await;
    match own_room.id(&bot.client).await {
        Some(room) => info!(alias = %own_room.alias, %room, "The bot's own room"),
        None => {
            warn!(alias = %own_room.alias, "The bot's own room is not known yet (asked again when needed): !plenum there is not answered until it is")
        }
    }

    match engine.wiki.check().await {
        Ok(user) => info!(%user, "Outline answers"),
        Err(e) => warn!("Outline does not answer yet (tried again every minute): {e:#}"),
    }
    for p in &engine.plenums {
        if bot
            .client
            .get_room(&p.room)
            .is_none_or(|r| r.state() != RoomState::Joined)
        {
            warn!(plenum = %p.key, room = %p.room, "Not in the plenum's room: posts there fail until it is joined");
        }
    }
    // A loop that ends ends the bot (restarted by Docker); one without a round for three
    // pauses plus a slow round makes the container unhealthy.
    supervise_ticking(
        "plenum calendars",
        3 * (config.calendar.refresh() + SLOW_ROUND),
        |alive| {
            calendar_loop(
                Arc::clone(&engine),
                nextcloud,
                config.calendar.clone(),
                alive,
            )
        },
    );
    // A tick may wait on Outline and Matrix many times (a close with its steps).
    supervise_ticking("plenum ticker", Duration::from_secs(15 * 60), |alive| {
        ticker(Arc::clone(&engine), alive)
    });
    match (&config.directory, config.members.enabled) {
        (Some(dir), true) if engine.plenums.iter().any(|p| p.group.is_some()) => {
            match Directory::new(dir, &bot.user_id) {
                Ok(directory) => {
                    let admins = (
                        bot.admin.admin_list().clone(),
                        config.security.admin_groups.clone(),
                    );
                    supervise_ticking(
                        "room members",
                        3 * (directory.config().refresh() + SLOW_ROUND),
                        |alive| members_loop(Arc::clone(&engine), directory, admins, alive),
                    );
                }
                Err(e) => warn!("Rooms: {e:#}; no room is managed"),
            }
        }
        _ => info!("Rooms: no plenum with a group, or [members] off: no room is managed"),
    }
    if let Some((directory, desk)) = link_requests {
        let chat = MatrixChat::new(
            bot.client.clone(),
            bot.admin.admin_list().clone(),
            bot.privacy(),
        );
        let (bot, engine) = (bot.clone(), Arc::clone(&engine));
        let state_path = store_path.join("state.json");
        supervise_ticking(
            "link requests",
            3 * (link_delivery::ROUND + SLOW_ROUND),
            |alive| link_loop(bot, engine, chat, directory, desk, state_path, alive),
        );
    }
    bot.run().await
}

/// Every [`link_delivery::ROUND`]: the link requests (and every `refresh_minutes` the whole
/// directory, for the accounts that may open a direct chat and for who claims an account),
/// then a [`link_delivery::round`]. Only the people of the groups the bot serves
/// (`Engine::managed_groups`, the subtenants' too) may ask for a code or write to the bot. The
/// first good read takes up the direct-chat invites held for it. A directory that is down is another service's
/// outage (`Alive::unavailable`; the deliveries under way go on); one that refuses the token or
/// answers what the bot cannot read, and Matrix or the state failing, are this loop's failure.
async fn link_loop(
    bot: Bot,
    engine: Arc<PlenumEngine>,
    chat: MatrixChat,
    directory: Directory,
    desk: link_delivery::Desk,
    state_path: std::path::PathBuf,
    alive: Alive,
) {
    alive.expect_every(link_delivery::ROUND);
    let pending = mxbot_common::status::queue("link_codes");
    let skipped = mxbot_common::status::gauge("link_codes_skipped");
    let gave_up = mxbot_common::status::gauge("link_codes_gave_up");
    let groups = engine.managed_groups();
    if groups.is_empty() {
        warn!("Link requests: no plenum has a group, so nobody may ask for a code or write to me");
    }
    let mut snapshot: Option<Snapshot> = None;
    let mut next_read = std::time::Instant::now();
    let mut first = true;
    loop {
        alive.tick();
        // the directory down (another service's outage), or refusing or unreadable (ours)
        let mut unavailable: Vec<String> = Vec::new();
        let mut failed: Vec<String> = Vec::new();
        let mut sort = |what: &str, e: anyhow::Error| {
            let line = format!("{what}: {e:#}");
            if directory::is_outage(&e) {
                unavailable.push(line);
            } else {
                failed.push(line);
            }
        };
        if std::time::Instant::now() >= next_read {
            match directory.snapshot(&Default::default()).await {
                Ok(read) => {
                    bot.dm_accounts().follow(&read, directory.config(), &groups);
                    snapshot = Some(read);
                    next_read = std::time::Instant::now() + directory.config().refresh();
                    if std::mem::take(&mut first) {
                        let bot = bot.clone();
                        tokio::spawn(async move { bot.process_pending_invites().await });
                    }
                }
                Err(e) => {
                    sort("the directory", e);
                    next_read = std::time::Instant::now() + Duration::from_secs(60);
                }
            }
        }
        let now = SystemTime::now();
        // a read too old says nothing about who claims an account
        let people = snapshot
            .as_ref()
            .filter(|s| !s.is_stale(directory.config(), now))
            .map(|s| &s.people);
        let requests = match directory.link_requests(&groups).await {
            Ok(requests) => {
                bot.dm_accounts()
                    .announce(&requests, directory.server_name(), now);
                Some(requests)
            }
            Err(e) => {
                sort("link requests", e);
                None
            }
        };
        let report = link_delivery::round(
            &chat,
            &desk,
            &engine.state,
            &state_path,
            requests.as_deref(),
            people,
            chrono::Utc::now(),
        )
        .await;
        pending.set_since(report.pending, report.oldest.map(SystemTime::from));
        skipped.set(report.skipped_day as f64);
        gave_up.set(report.gave_up_day as f64);
        failed.extend(report.errors.iter().map(|e| format!("link requests: {e}")));
        if !failed.is_empty() {
            alive.failed(failed.join("; "));
        } else if !unavailable.is_empty() {
            alive.unavailable(unavailable.join("; "));
        } else if report.did_something() || report.pending > 0 {
            alive.ok();
        } else {
            alive.idle();
        }
        tokio::time::sleep(link_delivery::ROUND).await;
    }
}

/// The longest a round of the calendar or members loop normally takes, for their health check.
const SLOW_ROUND: Duration = Duration::from_secs(5 * 60);

/// Every minute, on the minute, the first at the start: the engine works out what is due.
async fn ticker(engine: Arc<PlenumEngine>, alive: Alive) {
    alive.expect_every(Duration::from_secs(60));
    mxbot_common::schedule::drive(
        Ticker { engine, alive },
        None,
        Duration::from_secs(60),
        None,
    )
    .await
}

/// The rounds of [`ticker`]: the status file shows the task as declared (ticking), ticked here.
struct Ticker {
    engine: Arc<PlenumEngine>,
    alive: Alive,
}

impl mxbot_common::schedule::Rounds for Ticker {
    async fn round(
        &mut self,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Option<chrono::DateTime<chrono::Utc>> {
        let alive = &self.alive;
        alive.tick();
        let report = self.engine.tick(now).await;
        // a finished tick is a good round (without one, BotTaskLate fires half an hour after
        // every start); what failed in it is reported as such, an outage of the wiki apart
        if !report.failed.is_empty() {
            alive.failed(report.failed.join("; "));
        } else if !report.unavailable.is_empty() {
            alive.unavailable(report.unavailable.join("; "));
        } else {
            alive.ok();
        }
        let now = chrono::Utc::now();
        Some(now + until_next_minute(now))
    }
}

/// From `now` to the next full minute, in whole seconds (at least one).
fn until_next_minute(now: chrono::DateTime<chrono::Utc>) -> Duration {
    let secs = 60 - now.timestamp().rem_euclid(60) as u64;
    Duration::from_secs(secs.max(1))
}

/// Every plenum's calendar: made when missing and its shares kept in line with the plenum's
/// access (now and every hour, unless `[calendar] manage = false`), its occurrences from 30
/// days ago to 400 days ahead read every `refresh_minutes`. A calendar that cannot be read
/// changes nothing (the last answer stays).
async fn calendar_loop(
    engine: Arc<PlenumEngine>,
    nextcloud: calendar::Nextcloud,
    cfg: config::CalendarConfig,
    alive: Alive,
) {
    let every = cfg.refresh();
    alive.expect_every(every);
    let mut managed_at: Option<std::time::Instant> = None;
    loop {
        alive.tick();
        let mut unread: Vec<&str> = Vec::new();
        let manage =
            cfg.manage && managed_at.is_none_or(|at| at.elapsed() >= Duration::from_secs(3600));
        for p in &engine.plenums {
            if manage {
                match keep_calendar(&nextcloud, &cfg, p).await {
                    // A calendar made just now is empty: read at the next round, so that one
                    // someone deleted by mistake cancels nothing before it is noticed.
                    Ok(true) => {
                        warn!(plenum = %p.key, calendar = %p.calendar, "Calendar made (it was missing): its dates count once it has events");
                        engine.calendar_remade(&p.key).await;
                        continue;
                    }
                    Ok(false) => {}
                    Err(e) => {
                        warn!(plenum = %p.key, calendar = %p.calendar, "Calendar: {e:#}");
                        unread.push(&p.key);
                    }
                }
            }
            let today = chrono::Utc::now().with_timezone(&engine.tz).date_naive();
            let (from, to) = (
                today - chrono::Duration::days(30),
                today + chrono::Duration::days(400),
            );
            match nextcloud.events(&p.calendar, from, to, &engine.tz).await {
                Ok(events) => {
                    let occurrences = calendar::occurrences(&events, from, to);
                    engine
                        .apply_calendar(&p.key, occurrences, chrono::Utc::now())
                        .await;
                }
                Err(e) => {
                    warn!(plenum = %p.key, "Calendar not read ({e:#}); the dates stay as they were");
                    unread.push(&p.key);
                }
            }
        }
        if unread.is_empty() {
            alive.ok();
        } else {
            unread.dedup();
            alive.failed(format!("calendar not read: {}", unread.join(", ")));
        }
        if manage {
            managed_at = Some(std::time::Instant::now());
        }
        tokio::time::sleep(every).await;
    }
}

/// The calendar made when missing (true then) and its shares kept in line.
async fn keep_calendar(
    nextcloud: &calendar::Nextcloud,
    cfg: &config::CalendarConfig,
    p: &config::Plenum,
) -> Result<bool> {
    let made = nextcloud.ensure_calendar(&p.calendar, &p.name).await?;
    let wanted =
        calendar::wanted_shares(p.access, p.group.as_deref(), &cfg.house_group, &cfg.readers);
    let current = nextcloud.shares(&p.calendar).await?;
    let (set, remove) = calendar::plan_shares(&current, &wanted);
    for share in &set {
        nextcloud.share(&p.calendar, share).await?;
        info!(plenum = %p.key, principal = %share.principal, write = share.write, "Calendar shared");
    }
    for principal in &remove {
        nextcloud.unshare(&p.calendar, principal).await?;
        info!(plenum = %p.key, %principal, "Calendar share removed");
    }
    Ok(made)
}

/// The directory now and every `refresh_minutes` (one snapshot: its people and which groups
/// exist), the rooms after it. While it cannot be read, or a guard stops the round (a stale
/// read, a house group with nobody in it), the rooms stay as they are. A directory that is down
/// (unreachable, timing out, 5xx, 429: `directory::is_outage`) is another service's outage
/// (`Alive::unavailable`: in the status file and its alerts, never unhealthy, no restart); one
/// that refuses the token or answers what the bot cannot read, and a guard that stops the
/// round, count as failing (unhealthy after their time: someone has to fix the config or the
/// bot).
async fn members_loop(
    engine: Arc<PlenumEngine>,
    directory: Directory,
    (admins, admin_groups): (Admins, Vec<String>),
    alive: Alive,
) {
    alive.expect_every(directory.config().refresh());
    // the plenums' groups and the ones they require, and the subtenants' (a kitchen's room
    // requires them too: a group the read does not know leaves that room alone); the same the
    // link loop serves
    let wanted = engine.managed_groups();
    loop {
        let read = directory.snapshot(&wanted).await;
        // `[security] admin_groups`: their members' house accounts are admins while this read
        // may be used (a linked account never is).
        if let (Ok(snapshot), false) = (&read, admin_groups.is_empty()) {
            admins.follow(snapshot, directory.config(), &admin_groups);
        }
        let outage = read.as_ref().err().is_some_and(directory::is_outage);
        match engine.sync_members_after(read, chrono::Utc::now()).await {
            Ok(()) => alive.ok(),
            Err(why) if outage => alive.unavailable(format!("room members: {why}")),
            Err(why) => alive.failed(format!("room members: {why}")),
        }
        tokio::time::sleep(directory.config().refresh()).await;
    }
}

/// `!top` (maybe with a plenum key) as a reply: the message it answers is the topic, by its
/// author. None when it is no such reply or the message cannot be read.
async fn replied_topic(
    room: &Room,
    said: &Said,
    body: &str,
    keys: &[&str],
) -> Option<(String, String)> {
    let mut words = body.split_whitespace();
    if words.next().map(str::to_lowercase).as_deref() != Some("!top") {
        return None;
    }
    let rest: Vec<&str> = words.collect();
    let key = match rest.as_slice() {
        [] => None,
        [k] if keys.contains(k) => Some(*k),
        _ => return None,
    };
    // a plain reply, not a thread message that answers one
    let Some(Relation::Reply(reply)) = &said.content.relates_to else {
        return None;
    };
    let topic = match topic_of(room, &reply.in_reply_to.event_id).await {
        Ok(topic) => topic?,
        Err(e) => {
            warn!("The message a !top answers could not be read: {e}");
            return None;
        }
    };
    let command = match key {
        Some(k) => format!("!top {k} {}", topic.text),
        None => format!("!top {}", topic.text),
    };
    Some((command, topic.author))
}

/// A message as a topic (`!top` as a reply to it, 📌 on it).
struct Topic {
    /// Its text, trimmed.
    text: String,
    /// The name the room shows for its sender.
    author: String,
    sender: OwnedUserId,
    /// Its thread's root, or the message itself.
    thread: OwnedEventId,
}

/// The message `target` in `room` as a topic, read from the server. None: no text (media, a
/// notice, an empty or deleted message) or not there; Err: the server could not say.
async fn topic_of(
    room: &Room,
    target: &EventId,
) -> Result<Option<Topic>, mxbot_common::matrix_sdk::Error> {
    let event = match room.event(target, None).await {
        Ok(e) => e,
        Err(e) if matches!(e.client_api_error_kind(), Some(ErrorKind::NotFound)) => {
            return Ok(None)
        }
        Err(e) => return Err(e),
    };
    let Ok(AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::RoomMessage(
        SyncMessageLikeEvent::Original(original),
    ))) = event.raw().deserialize()
    else {
        return Ok(None);
    };
    let thread = mxbot_common::send::thread_root(&original);
    let Some(Read::Said(said)) = dispatch::read_message(original.content) else {
        return Ok(None);
    };
    let text = said.body.trim();
    if !said.is_text() || text.is_empty() {
        return Ok(None);
    }
    let author = mxbot_common::format::fetch_names(room, &[original.sender.as_str()])
        .await
        .remove(original.sender.as_str())
        .unwrap_or_else(|| original.sender.localpart().to_owned());
    Ok(Some(Topic {
        text: text.to_owned(),
        author,
        sender: original.sender,
        thread,
    }))
}

/// The reaction that makes a message a topic ([`on_pin`]).
const PIN: &str = "📌";

/// Whether a reaction event (as it came) is a [`PIN`].
fn is_pin(raw: &mxbot_common::matrix_sdk::ruma::serde::Raw<AnySyncTimelineEvent>) -> bool {
    raw.get_field::<serde_json::Value>("content")
        .ok()
        .flatten()
        .and_then(|content| {
            (content["m.relates_to"]["key"].as_str())
                .map(|key| mxbot_common::reaction::is_one_of(key, &[PIN]))
        })
        .unwrap_or(false)
}

/// 📌 on a message in a plenum's room (`[topics] pin_reaction`): the message is a topic, as
/// `!top` as a reply to it makes it, and the bot answers as it does there, in reply to the
/// message. Nothing when the topic is there already (a second 📌, a `!top` for it), for the
/// bot's own messages (a 📌 there keeps a link at hand) and for anything but text. While the
/// server cannot show the message, the 📌 comes again. Taking it back takes nothing back, as
/// deleting a `!top` does not.
async fn on_pin(me: &UserId, engine: &PlenumEngine, event: &Event, reaction: Reaction) -> Outcome {
    if !engine.pin_topics || !mxbot_common::reaction::is_one_of(&reaction.key, &[PIN]) {
        return Outcome::Done;
    }
    let room = &event.room;
    let topic = match topic_of(room, &reaction.target).await {
        Ok(Some(topic)) if topic.sender != me => topic,
        Ok(_) => return Outcome::Done,
        Err(e) => {
            warn!("The message a 📌 is on could not be read (asked again later): {e}");
            return Outcome::RetryIn(private::ASK_AGAIN);
        }
    };
    let Some(answer) = engine
        .pin(
            room.room_id(),
            &topic.author,
            &topic.text,
            chrono::Utc::now(),
        )
        .await
    else {
        return Outcome::Done;
    };
    info!(room = %room.room_id(), "A message with 📌 is a topic");
    let content = if topic.thread == reaction.target {
        message(&answer, &[]).reply_to(&reaction.target)
    } else {
        message(&answer, &[]).thread_reply(&topic.thread, &reaction.target)
    };
    let key = SendKey::new("plenum:pin", &event.event_id);
    if let Err(e) = send::post(room, &content, &key).await {
        error!("Answering in {} failed: {e}", room.room_id());
    }
    Outcome::Done
}

/// The text of a message `read_message` read: a new text message's (its reply fallback
/// dropped), or an edit's new text, with the message it edits; None for anything but text.
/// As minutes ([`minutes_text`]).
fn text_of(content: &RoomMessageEventContent) -> Option<(Option<OwnedEventId>, String)> {
    match dispatch::read_message(content.clone())? {
        Read::Said(said) if said.is_text() => {
            Some((None, minutes_text(said.msgtype(), &said.body)))
        }
        Read::Edit(edit) if matches!(edit.new_content.msgtype, MessageType::Text(_)) => {
            let body = minutes_text(&edit.new_content.msgtype, &edit.body);
            Some((Some(edit.target), body))
        }
        _ => None,
    }
}

/// A text message's text as minutes: its body, or (a body without any Markdown while its HTML
/// has headings, lists or emphasis, as some clients send them) the HTML as Markdown
/// ([`html::minutes_source`]), so the structure is not lost. For an edit: its `m.new_content`.
fn minutes_text(msgtype: &MessageType, body: &str) -> String {
    let html = match msgtype {
        MessageType::Text(t) => t
            .formatted
            .as_ref()
            .filter(|f| f.format == MessageFormat::Html)
            .map(|f| f.body.as_str()),
        _ => None,
    };
    html::minutes_source(body, html)
}

/// Whether a command is `!minutes …`.
fn is_minutes_command(body: &str) -> bool {
    body.split_whitespace()
        .next()
        .is_some_and(|w| w.eq_ignore_ascii_case("!minutes"))
}

/// The name a room shows for `user`.
async fn name_of(room: &Room, user: &UserId) -> String {
    mxbot_common::format::fetch_names(room, &[user.as_str()])
        .await
        .remove(user.as_str())
        .unwrap_or_else(|| user.localpart().to_owned())
}

/// The message a `!minutes` command is about: the one it answers. In a thread, `!minutes
/// undo` and `!minutes <day>` without an answer are about the thread's first message (the
/// bot's thread reply says to answer there); a bare `!minutes` in a thread stays the overview.
///
/// With chat minutes switched off (`from_chat` false) a bare `!minutes` is about no message:
/// as an answer too it is the overview it always was.
fn minutes_target(said: &Said, command: &Command, from_chat: bool) -> Option<OwnedEventId> {
    if !from_chat && matches!(command, Command::Overview(_)) {
        return None;
    }
    if let Some(target) = said.replied_to() {
        return Some(target.clone());
    }
    let about_minutes = matches!(command, Command::Undo(_) | Command::Take { text: None, .. });
    said.thread_root().filter(|_| about_minutes).cloned()
}

/// A message of the room as the bot can read it.
async fn room_message(room: &Room, id: &OwnedEventId) -> Option<OriginalSyncRoomMessageEvent> {
    let event = match room.event(id, None).await {
        Ok(e) => e,
        Err(e) => {
            warn!("The message a !minutes is about could not be read: {e}");
            return None;
        }
    };
    match event.raw().deserialize() {
        Ok(AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::RoomMessage(
            SyncMessageLikeEvent::Original(original),
        ))) => Some(original),
        _ => None,
    }
}

/// The text `original` shows now: its sender's latest edit to text, as the server has the
/// edits; None: not edited, or the edits could not be read (the message counts as it was sent).
async fn latest_edit(room: &Room, original: &OriginalSyncRoomMessageEvent) -> Option<String> {
    match dispatch::edits(room, &original.event_id, &original.sender).await {
        Ok(edits) => (edits.into_iter())
            .find(|e| matches!(e.edit.new_content.msgtype, MessageType::Text(_)))
            .map(|e| minutes_text(&e.edit.new_content.msgtype, &e.edit.body)),
        Err(e) => {
            warn!("The edits of a message could not be read (taken as it was sent): {e}");
            None
        }
    }
}

/// The message `target` as minutes for a `!minutes` about it, as it reads now (its latest
/// edit). None: nothing a person wrote (the bot's own message; its thread reply stands for
/// the message it answers). Err: what to say.
async fn replied_minutes(
    room: &Room,
    target: &OwnedEventId,
    me: &UserId,
    keys: &[&str],
) -> Result<Option<ChatMessage>, String> {
    const UNREADABLE: &str =
        "⚠️ I cannot read the message you answered (yet). Please try again in a moment.";
    let Some(mut original) = room_message(room, target).await else {
        return Err(UNREADABLE.to_owned());
    };
    if original.sender == me {
        // the bot's thread reply: the minutes are the thread's first message
        let root = mxbot_common::send::thread_root(&original);
        if root == original.event_id {
            return Ok(None);
        }
        match room_message(room, &root).await {
            Some(first) if first.sender != me => original = first,
            Some(_) => return Ok(None),
            None => return Err(UNREADABLE.to_owned()),
        }
    }
    let Some((None, body)) = text_of(&original.content) else {
        return Err("Only a text message can be minutes.".to_owned());
    };
    let body = latest_edit(room, &original).await.unwrap_or(body);
    Ok(Some(ChatMessage {
        event: original.event_id.to_string(),
        thread: mxbot_common::send::thread_root(&original).to_string(),
        sender: original.sender.clone(),
        sender_name: name_of(room, &original.sender).await,
        body: minutes::without_command(&body, keys).to_owned(),
        sent_at: original
            .origin_server_ts
            .to_system_time()
            .map_or_else(chrono::Utc::now, chrono::DateTime::<chrono::Utc>::from),
    }))
}

/// The bot's commands, for the pipeline: a message whose first word is one of these is a
/// command (older than [`COMMAND_MAX_AGE`] it is history and dropped; minutes are no command
/// and taken whatever their age). What follows the word is `commands::parse_for`'s and
/// [`LinkDesk::answer`]'s; the help is `engine::help` and [`ADMIN_HELP`].
const COMMANDS: Commands = Commands::flat(&[
    Spec::new("plenum", "📋", "the overview, help and settings"),
    Spec::new("top", "📌", "a topic for the next protocol"),
    Spec::new("minutes", "📝", "minutes, their publication, the close"),
    Spec::new("members", "👥", "the rooms' held removals"),
    Spec::new(
        "link",
        "🔗",
        "the link code for an account on another server",
    ),
]);

/// How the bot receives: minutes, their edits and deletions from the plenums' rooms; its
/// commands there, in its own room and (through the admin console) in an admin's direct chat;
/// `!link` anywhere ([`takes`]). One queue per room: a room's events in order, rooms side by
/// side; the engine itself does one thing at a time (its state lock), with its ticker, calendar,
/// members and link loops.
fn inbound(
    bot: &Bot,
    engine: &Arc<PlenumEngine>,
    link_desk: &Arc<LinkDesk>,
    own_room: &Arc<OwnRoom>,
) -> InboundBuilder {
    let rooms = Arc::new(engine.rooms());
    bot.inbound()
        .commands(COMMANDS)
        .max_age(Kind::Command, COMMAND_MAX_AGE)
        .max_age_of("top", TOP_MAX_AGE)
        // a 📌 is a `!top` (`on_pin`): as old as one may be
        .max_age(Kind::Reaction, TOP_MAX_AGE)
        // a gap in the sync: what it skipped, a day back (minutes, their edits and deletions,
        // `!top` and 📌; other commands are older than they may be by then)
        .recover_messages(TOP_MAX_AGE)
        // from an admin's direct chat only their commands: no minutes, edits or 📌 from there
        .console_commands_only()
        .rooms(Rooms::check_command({
            let (rooms, own_room, client, pins) = (
                Arc::clone(&rooms),
                Arc::clone(own_room),
                bot.client.clone(),
                engine.pin_topics,
            );
            move |event: Event, kind: Kind, call: Option<Call>| {
                let (rooms, own_room, client) =
                    (Arc::clone(&rooms), Arc::clone(&own_room), client.clone());
                async move { takes(&rooms, &own_room, &client, &event, kind, call, pins).await }
            }
        }))
        .on_message({
            let engine = Arc::clone(engine);
            move |event: Event, said: Said| {
                let engine = Arc::clone(&engine);
                async move { on_said(&engine, &event, said).await }
            }
        })
        .on_edit({
            let engine = Arc::clone(engine);
            move |event: Event, edit: Edit| {
                let engine = Arc::clone(&engine);
                async move { on_edit(&engine, &event, edit).await }
            }
        })
        .on_command({
            let (bot, engine, link_desk) = (bot.clone(), Arc::clone(engine), Arc::clone(link_desk));
            move |event: Event, command: dispatch::Command| {
                let (bot, engine, link_desk, rooms) = (
                    bot.clone(),
                    Arc::clone(&engine),
                    Arc::clone(&link_desk),
                    Arc::clone(&rooms),
                );
                async move { on_command(&bot, &engine, &link_desk, &rooms, &event, command.said).await }
            }
        })
        .on_reaction({
            let (me, engine) = (bot.user_id.clone(), Arc::clone(engine));
            move |event: Event, reaction: Reaction| {
                let (me, engine) = (me.clone(), Arc::clone(&engine));
                async move { on_pin(&me, &engine, &event, reaction).await }
            }
        })
        // A deleted minutes message is withdrawn (docs/CHAT-MINUTES.md).
        .on_redaction({
            let engine = Arc::clone(engine);
            move |event: Event, redaction: Redaction| {
                let engine = Arc::clone(&engine);
                async move {
                    if let (true, Some(target)) = (engine.minutes.from_chat, redaction.target) {
                        engine
                            .redacted(event.room.room_id(), target.as_str(), chrono::Utc::now())
                            .await;
                    }
                }
            }
        })
}

/// Whether the bot takes an event of `kind` from its room: minutes (messages), their edits and
/// deletions from a plenum's room, and with `pins` a 📌 there ([`on_pin`]); a command there and
/// in the bot's own room ([`OwnRoom`]);
/// `!link` anywhere (a direct chat from an account the directory knows takes only that, and
/// elsewhere it says where to ask). An admin's `!` text from their direct chat counts anyway
/// (the console, `console_commands_only`); their other events there do not.
async fn takes(
    rooms: &HashSet<OwnedRoomId>,
    own_room: &OwnRoom,
    client: &Client,
    event: &Event,
    kind: Kind,
    call: Option<Call>,
    pins: bool,
) -> bool {
    let room = event.room.room_id();
    match kind {
        Kind::Message | Kind::Command | Kind::Edit | Kind::Redaction if rooms.contains(room) => {
            true
        }
        Kind::Reaction => pins && rooms.contains(room) && is_pin(&event.raw),
        Kind::Command => {
            is_link(call.as_ref()) || takes_commands(room, own_room.id(client).await.as_deref())
        }
        _ => false,
    }
}

/// Whether a command is `!link` (as the table read it).
fn is_link(call: Option<&Call>) -> bool {
    matches!(call, Some(Call::Run { spec, .. }) if spec.name == "link")
}

/// Whether minutes from `sender` count: minutes from the chat are on, and it is no `[members]
/// keep` account.
fn minutes_from(engine: &PlenumEngine, sender: &UserId) -> bool {
    engine.minutes.from_chat && !engine.keep.contains(sender)
}

/// When `event` was sent, by the server's clock (now if it cannot say).
fn sent_at(event: &Event, now: chrono::DateTime<chrono::Utc>) -> chrono::DateTime<chrono::Utc> {
    event
        .sent_at
        .to_system_time()
        .map_or(now, chrono::DateTime::<chrono::Utc>::from)
}

/// The thread a message is in: its root, or the message itself.
fn thread_of(event: &Event, said: &Said) -> String {
    said.thread_root().unwrap_or(&event.event_id).to_string()
}

/// A message in a plenum's room that is no command: taken when it is minutes. No text but
/// `m.text`, no `!…` the bot does not know (an admin's from their chat comes here too).
async fn on_said(engine: &PlenumEngine, event: &Event, said: Said) {
    if !said.is_text() || said.body.trim_start().starts_with('!') {
        return;
    }
    let body = minutes_text(said.msgtype(), &said.body);
    if !minutes_from(engine, &event.sender) || !minutes::is_minutes(&body) {
        return;
    }
    let now = chrono::Utc::now();
    let m = ChatMessage {
        event: event.event_id.to_string(),
        thread: thread_of(event, &said),
        sender: event.sender.clone(),
        sender_name: name_of(&event.room, &event.sender).await,
        body,
        sent_at: sent_at(event, now),
    };
    engine.message(event.room.room_id(), m, now).await;
}

/// An edit in a plenum's room (its new text, from `m.new_content`): taken minutes follow it,
/// and one that makes a message minutes takes it. An edit counts only by the original's sender:
/// for taken minutes the engine has the sender; for a message not taken the server is asked
/// (while it cannot say, the edit comes again).
async fn on_edit(engine: &PlenumEngine, event: &Event, edit: Edit) -> Outcome {
    if !matches!(edit.new_content.msgtype, MessageType::Text(_)) {
        return Outcome::Done;
    }
    if !minutes_from(engine, &event.sender) {
        return Outcome::Done;
    }
    let room = &event.room;
    let now = chrono::Utc::now();
    let body = minutes_text(&edit.new_content.msgtype, &edit.body);
    // an edit that makes minutes of a message: answered in that message's own thread
    // (unreadable: its own)
    let thread = if !minutes::is_minutes(&body)
        || engine.is_taken(room.room_id(), edit.target.as_str()).await
    {
        None
    } else {
        match edit.original(event).await {
            Original::BySender(original) => match original.raw().deserialize() {
                Ok(AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::RoomMessage(
                    SyncMessageLikeEvent::Original(o),
                ))) => Some(mxbot_common::send::thread_root(&o).to_string()),
                _ => None,
            },
            Original::NotBySender => return Outcome::Done,
            Original::Unsure => return Outcome::RetryIn(private::ASK_AGAIN),
        }
    };
    let name = name_of(room, &event.sender).await;
    engine
        .edited_in_thread(
            room.room_id(),
            edit.target.as_str(),
            thread.as_deref(),
            &event.sender,
            &name,
            &body,
            sent_at(event, now),
            now,
        )
        .await;
    Outcome::Done
}

/// A command of the bot's (`said`: the message, its text without a reply's fallback), from a
/// room [`takes`] lets through or from an admin's direct chat ([`Event::console`]).
async fn on_command(
    bot: &Bot,
    engine: &PlenumEngine,
    link_desk: &LinkDesk,
    rooms: &HashSet<OwnedRoomId>,
    event: &Event,
    said: Said,
) -> Outcome {
    let room = &event.room;
    let body = said.body.as_str();
    // `!link` from an account on another server, in its private chat with the bot (the one
    // verdict; anywhere else it only says where). The code is in the answer only, never in the
    // log. While the server cannot say whether the chat is private, the command comes again.
    if LinkDesk::asks(body) {
        let direct = !rooms.contains(room.room_id())
            && match engine.chat.chats.check(room, &event.sender).await {
                private::Privacy::Private => true,
                private::Privacy::NotPrivate(_) => false,
                private::Privacy::Unknown => return Outcome::RetryIn(private::ASK_AGAIN),
            };
        if let Some(answer) = link_desk.answer(&event.sender, body, direct, SystemTime::now()) {
            info!(user = %event.sender, room = %room.room_id(), direct, "!link answered");
            let answer = message(&answer, &[]);
            if let Err(e) = send::post(room, &answer, &SendKey::fresh()).await {
                error!("Answering in {} failed: {e}", room.room_id());
            }
            return Outcome::Done;
        }
    }
    answer_command(bot, engine, rooms, event, said).await;
    Outcome::Done
}

/// A command of the bot's other than `!link` ([`on_command`]).
async fn answer_command(
    bot: &Bot,
    engine: &PlenumEngine,
    rooms: &HashSet<OwnedRoomId>,
    event: &Event,
    said: Said,
) {
    let room = &event.room;
    let now = chrono::Utc::now();
    let sent_at = sent_at(event, now);
    let in_plenum_room = rooms.contains(room.room_id());
    let body = said.body.as_str();
    let keys: Vec<&str> = engine
        .plenums
        .iter()
        .filter(|p| !in_plenum_room || p.room == room.room_id())
        .map(|p| p.key.as_str())
        .collect();
    // `!top` as the answer to a message: that message is the topic, by its author.
    let replied = if in_plenum_room {
        replied_topic(room, &said, body, &keys).await
    } else {
        None
    };
    let (body, author) = match &replied {
        Some((command, author)) => (command.as_str(), Some(author.clone())),
        None => (body, None),
    };
    let Some(command) = commands::parse_for(body, &keys) else {
        return;
    };
    let name = match author {
        Some(a) => a,
        None => name_of(room, &event.sender).await,
    };
    // `!minutes` about a message: the one it answers, or its own text
    let mut origin = Origin::default();
    if in_plenum_room && is_minutes_command(body) {
        match &command {
            Command::Take {
                text: Some(text), ..
            } => {
                origin.this = Some(ChatMessage {
                    event: event.event_id.to_string(),
                    thread: thread_of(event, &said),
                    sender: event.sender.clone(),
                    sender_name: name.clone(),
                    body: text.clone(),
                    sent_at,
                })
            }
            Command::Overview(_) | Command::Take { .. } | Command::Undo(_) => {
                let on = engine.minutes.from_chat;
                if let Some(target) = minutes_target(&said, &command, on) {
                    match replied_minutes(room, &target, &bot.user_id, &keys).await {
                        Ok(m) => origin.replied = m,
                        Err(why) => {
                            let content = message(&why, &[]);
                            let key = SendKey::fresh();
                            if let Err(e) = send::post(room, &content, &key).await {
                                error!("Answering in {} failed: {e}", room.room_id());
                            }
                            return;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let sender = Sender {
        id: event.sender.clone(),
        name,
    };
    let scope = if event.console {
        Scope::AdminDm
    } else {
        Scope::Room
    };
    for answer in engine
        .answer(room.room_id(), &sender, command, origin, now, scope)
        .await
    {
        let content = message(&answer, &[]);
        if let Err(e) = send::post(room, &content, &SendKey::fresh()).await {
            error!("Answering in {} failed: {e}", room.room_id());
        }
    }
}

/// The bot's own room, known by its room ID: the alias `#<bot localpart>:<bot server>` (`make
/// matrix-rooms` creates the room so) resolved on the bot's own homeserver, which alone says
/// where an alias on its server points. Never by a room's `m.room.canonical_alias`: that is
/// state whoever made the room sets, and a server other than the house's does not check it, so
/// a direct chat a stranger made (an account a link request names, say) could call itself the
/// bot's room and get `!plenum`'s overview.
///
/// Resolved once and kept; while it cannot be (the homeserver busy, the room not made yet) it
/// is asked again at most once a minute, and no room is the own room meanwhile.
struct OwnRoom {
    alias: OwnedRoomAliasId,
    id: std::sync::Mutex<Option<OwnedRoomId>>,
    tried: std::sync::Mutex<Option<std::time::Instant>>,
}

impl OwnRoom {
    fn of(bot: &UserId) -> Self {
        let alias = format!("#{}:{}", bot.localpart(), bot.server_name());
        Self {
            alias: RoomAliasId::parse(alias).expect("a user ID's parts make an alias"),
            id: std::sync::Mutex::new(None),
            tried: std::sync::Mutex::new(None),
        }
    }

    /// The room's ID, asked of the homeserver the first time (and after a failure, once a
    /// minute at most).
    async fn id(&self, client: &Client) -> Option<OwnedRoomId> {
        if let Some(id) = self.id.lock().unwrap().clone() {
            return Some(id);
        }
        {
            let mut tried = self.tried.lock().unwrap();
            if tried.is_some_and(|at| at.elapsed() < Duration::from_secs(60)) {
                return None;
            }
            *tried = Some(std::time::Instant::now());
        }
        match client.resolve_room_alias(&self.alias).await {
            Ok(answer) => {
                *self.id.lock().unwrap() = Some(answer.room_id.clone());
                Some(answer.room_id)
            }
            Err(e) => {
                warn!(alias = %self.alias, "The bot's own room could not be resolved: {e}");
                None
            }
        }
    }
}

/// Whether a command in `room`, which is no plenum's room, is taken (`!plenum`, …): in the
/// bot's own room, `own` (its ID, [`OwnRoom`]; `None` while unknown). Anywhere else, a direct
/// chat of an account the directory knows or one a link request names, only `!link` is
/// answered; an admin's direct chat takes them through the admin console ([`takes`]).
fn takes_commands(room: &RoomId, own: Option<&RoomId>) -> bool {
    own == Some(room)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message_event(content: serde_json::Value) -> OriginalSyncRoomMessageEvent {
        serde_json::from_value(serde_json::json!({
            "type": "m.room.message",
            "event_id": "$new",
            "sender": "@anna:example.org",
            "origin_server_ts": 1_800_000_000_000u64,
            "content": content,
        }))
        .unwrap()
    }

    /// The message as the pipeline hands it on.
    fn said(ev: &OriginalSyncRoomMessageEvent) -> Said {
        match dispatch::read_message(ev.content.clone()) {
            Some(Read::Said(said)) => said,
            other => panic!("not said: {other:?}"),
        }
    }

    fn replied_to(ev: &OriginalSyncRoomMessageEvent) -> Option<OwnedEventId> {
        said(ev).replied_to().cloned()
    }

    #[test]
    fn the_chat_template_is_sent_as_plain_text() {
        let template = "Minutes House plenum\nDecisions:\n-\n\nTasks:\n-";
        let json = message_for(template, &[], Notice::Template).to_json(None);
        assert!(json.get("formatted_body").is_none(), "{json}");
        assert_eq!(json["body"], template);
        let json = message_for("**x**", &[], Notice::Link).to_json(None);
        assert!(json.get("formatted_body").is_some(), "{json}");
    }

    /// An edit event of full minutes (invented content): read as the edited message's
    /// new text, from `m.new_content` (not the "* " fallback), and read as those minutes.
    #[test]
    fn the_edit_of_the_full_minutes_is_read_as_its_new_text() {
        let ev: OriginalSyncRoomMessageEvent =
            serde_json::from_str(include_str!("record/fixtures/plenum-full.edit.json")).unwrap();
        let (target, body) = text_of(&ev.content).expect("a text edit");
        assert_eq!(target.unwrap().as_str(), "$minutes-2026-11-22:example.org");
        assert!(!body.starts_with("* "), "{body}");
        assert_eq!(
            body.trim_end(),
            include_str!("record/fixtures/plenum-full.md").trim_end()
        );
        assert!(minutes::is_minutes(&body));
        let r = minutes::read(&body);
        assert!(
            r.decisions.iter().any(|d| d.contains("Geschirrspüler")),
            "{r:?}"
        );
        assert!(r.postponed.len() >= 2, "{r:?}");
    }

    /// A client that sends the structure only as HTML (the body flat): read from the HTML.
    #[test]
    fn minutes_only_formatted_in_html_keep_their_structure() {
        let ev = message_event(serde_json::json!({
            "msgtype": "m.text",
            "body": "Protokoll Hausplenum\nBeamer\nBeschluss: wir warten\nAufgaben\nBen fragt den Vermieter",
            "format": "org.matrix.custom.html",
            "formatted_body": "<p>Protokoll Hausplenum</p><h3>Beamer</h3><p>Beschluss: wir warten</p><p><strong>Aufgaben</strong></p><ul><li>Ben fragt den Vermieter</li></ul>",
        }));
        let (_, body) = text_of(&ev.content).unwrap();
        assert!(
            body.contains("### Beamer") && body.contains("- Ben fragt den Vermieter"),
            "{body}"
        );
        let r = minutes::read(&body);
        assert_eq!(r.tasks, ["Ben fragt den Vermieter"], "{r:?}");
    }

    #[test]
    fn the_three_event_kinds_are_read_from_their_json() {
        // an original message, also a reply (its fallback dropped)
        let ev = message_event(serde_json::json!({"msgtype": "m.text", "body": "Protokoll\nx"}));
        assert_eq!(text_of(&ev.content), Some((None, "Protokoll\nx".into())));
        assert_eq!(mxbot_common::send::thread_root(&ev).as_str(), "$new");
        assert_eq!(replied_to(&ev), None);
        let ev = message_event(serde_json::json!({
            "msgtype": "m.text",
            "body": "> <@ben:example.org> Protokoll\n\n!minutes",
            "m.relates_to": {"m.in_reply_to": {"event_id": "$minutes"}},
        }));
        assert_eq!(text_of(&ev.content), Some((None, "!minutes".into())));
        assert_eq!(replied_to(&ev).unwrap().as_str(), "$minutes");

        // a replacement: the new content, not the "* " fallback
        let ev = message_event(serde_json::json!({
            "msgtype": "m.text",
            "body": "* Protokoll neu",
            "m.new_content": {"msgtype": "m.text", "body": "Protokoll neu"},
            "m.relates_to": {"rel_type": "m.replace", "event_id": "$old"},
        }));
        assert_eq!(
            text_of(&ev.content),
            Some((Some("$old".try_into().unwrap()), "Protokoll neu".into()))
        );

        // a thread reply: answered in its thread; a reply to a thread message only when it
        // answers one, not the client's fallback
        let ev = message_event(serde_json::json!({
            "msgtype": "m.text",
            "body": "Protokoll im Thread",
            "m.relates_to": {"rel_type": "m.thread", "event_id": "$root",
                             "is_falling_back": true, "m.in_reply_to": {"event_id": "$last"}},
        }));
        assert_eq!(mxbot_common::send::thread_root(&ev).as_str(), "$root");
        assert_eq!(replied_to(&ev), None);
        let ev = message_event(serde_json::json!({
            "msgtype": "m.text",
            "body": "!minutes",
            "m.relates_to": {"rel_type": "m.thread", "event_id": "$root",
                             "is_falling_back": false, "m.in_reply_to": {"event_id": "$part2"}},
        }));
        assert_eq!(replied_to(&ev).unwrap().as_str(), "$part2");

        // no text: nothing
        let ev = message_event(
            serde_json::json!({"msgtype": "m.image", "body": "x.png", "url": "mxc://example.org/a"}),
        );
        assert_eq!(text_of(&ev.content), None);

        assert!(is_minutes_command("!Minutes 15.11."));
        assert!(!is_minutes_command("!plenum"));
    }

    #[test]
    fn a_minutes_command_in_a_thread_is_about_its_first_message() {
        let in_thread = |body: &str| {
            message_event(serde_json::json!({
                "msgtype": "m.text",
                "body": body,
                "m.relates_to": {"rel_type": "m.thread", "event_id": "$minutes",
                                 "is_falling_back": true, "m.in_reply_to": {"event_id": "$receipt"}},
            }))
        };
        let target = |body: &str| {
            let command = commands::parse_for(body, &[]).unwrap();
            minutes_target(&said(&in_thread(body)), &command, true).map(|id| id.to_string())
        };
        assert_eq!(target("!minutes undo").as_deref(), Some("$minutes"));
        assert_eq!(target("!minutes 15.11.").as_deref(), Some("$minutes"));
        // a bare `!minutes` there is the overview, as anywhere
        assert_eq!(target("!minutes"), None);
        // an answer names its message, in a thread or not
        let ev = message_event(serde_json::json!({
            "msgtype": "m.text",
            "body": "!minutes undo",
            "m.relates_to": {"m.in_reply_to": {"event_id": "$other"}},
        }));
        let undo = commands::parse_for("!minutes undo", &[]).unwrap();
        assert_eq!(
            minutes_target(&said(&ev), &undo, true).unwrap().as_str(),
            "$other"
        );
        // outside a thread and no answer: none
        let ev = message_event(serde_json::json!({"msgtype": "m.text", "body": "!minutes undo"}));
        assert_eq!(minutes_target(&said(&ev), &undo, true), None);
        // switched off: `!minutes` as an answer is the overview, whatever it answers
        let ev = message_event(serde_json::json!({
            "msgtype": "m.text",
            "body": "!minutes",
            "m.relates_to": {"m.in_reply_to": {"event_id": "$other"}},
        }));
        let bare = commands::parse_for("!minutes", &[]).unwrap();
        assert_eq!(minutes_target(&said(&ev), &bare, false), None);
        assert_eq!(
            minutes_target(&said(&ev), &bare, true).unwrap().as_str(),
            "$other"
        );
    }

    #[test]
    fn the_own_room_is_known_by_its_id_and_nothing_else() {
        let own = <&RoomId>::try_from("!own:house.org").unwrap();
        // a direct chat a stranger made, whatever alias it gives itself: not the own room
        let forged = <&RoomId>::try_from("!forged:evil.example").unwrap();
        assert!(takes_commands(own, Some(own)));
        assert!(!takes_commands(forged, Some(own)));
        // while the own room is unknown, no room is it
        assert!(!takes_commands(own, None));
        // the alias the ID is asked for: the bot's localpart on the bot's server
        let me = <&UserId>::try_from("@plenum-bot:house.org").unwrap();
        assert_eq!(OwnRoom::of(me).alias.as_str(), "#plenum-bot:house.org");
    }

    #[test]
    fn a_direct_chat_from_a_known_account_answers_only_link() {
        let desk = LinkDesk::new(Some(b"test-key".to_vec()), "house.org", None);
        let stranger = <&UserId>::try_from("@anna:matrix.org").unwrap();
        let dm = <&RoomId>::try_from("!dm:matrix.org").unwrap();
        let own = <&RoomId>::try_from("!own:house.org").unwrap();
        let now = SystemTime::now();
        // `!link` is answered there (with the code)
        let answer = desk.answer(stranger, "!link anna", true, now).unwrap();
        assert!(answer.contains("anna"), "{answer}");
        // anything else is no `!link`, and the room takes no commands: `!plenum` goes unanswered
        for body in ["!plenum", "!members", "!top x", "!plenum help"] {
            assert!(desk.answer(stranger, body, true, now).is_none(), "{body}");
            assert!(!takes_commands(dm, Some(own)), "{body}");
        }
    }

    // ── What the adapter sends ──────────────────────────────────────────────

    fn sent(message: Message) -> serde_json::Value {
        message.to_json(None)
    }

    const NOTICES: [Notice; 8] = [
        Notice::Link,
        Notice::Moved,
        Notice::Reminder,
        Notice::Cancelled,
        Notice::Summary,
        Notice::Setting,
        Notice::MinutesMissing,
        Notice::Template,
    ];

    #[test]
    fn what_each_kind_of_message_sends() {
        use serde_json::json;
        let anna: OwnedUserId = "@anna:example.org".try_into().unwrap();
        let md = "📅 **House plenum** on Thu\n[Page](https://wiki.example/doc/x)";
        let html = json!({"msgtype": "m.text", "body": md, "format": "org.matrix.custom.html",
                          "formatted_body": "<p>📅 <strong>House plenum</strong> on Thu\n<a href=\"https://wiki.example/doc/x\">Page</a></p>",
                          "m.mentions": {"user_ids": ["@anna:example.org"]}});
        for notice in NOTICES {
            let json = sent(message_for(md, std::slice::from_ref(&anna), notice));
            if notice == Notice::Template {
                assert_eq!(
                    json,
                    json!({"msgtype": "m.text", "body": md,
                           "m.mentions": {"user_ids": ["@anna:example.org"]}}),
                    "{notice:?}"
                );
            } else {
                assert_eq!(json, html, "{notice:?}");
            }
        }
        let mut nobody = html.clone();
        nobody["m.mentions"] = json!({});
        assert_eq!(sent(message(md, &[])), nobody);
    }

    #[test]
    fn what_an_edit_and_a_reply_send() {
        use serde_json::json;
        let md = "**Topics** · 2";
        let body = json!({"msgtype": "m.text", "body": md, "format": "org.matrix.custom.html",
                          "formatted_body": "<p><strong>Topics</strong> · 2</p>", "m.mentions": {}});
        let mut edit = json!({"msgtype": "m.text", "body": "* **Topics** · 2",
                              "format": "org.matrix.custom.html",
                              "formatted_body": "* <p><strong>Topics</strong> · 2</p>",
                              "m.mentions": {}});
        edit["m.new_content"] = body.clone();
        edit["m.relates_to"] = json!({"rel_type": "m.replace", "event_id": "$link:example.org"});
        assert_eq!(
            sent(edit_message(md, "$link:example.org".try_into().unwrap())),
            edit
        );
        let mut reply = body;
        reply["m.relates_to"] = json!({"rel_type": "m.thread", "event_id": "$root:example.org",
                                       "m.in_reply_to": {"event_id": "$top:example.org"}});
        assert_eq!(
            sent(reply_message(
                md,
                "$root:example.org".try_into().unwrap(),
                "$top:example.org".try_into().unwrap()
            )),
            reply
        );
    }

    #[test]
    fn a_value_the_engine_made_safe_is_shown_as_text_and_mentions_nobody() {
        // a title, a line from the minutes or a topic, as the engine puts it in its Markdown
        let eve = "@eve:example.org **now** [click](https://evil.example)";
        let json = message(&format!("📌 {}", crate::minutes::literal(eve)), &[]).to_json(None);
        assert_eq!(json["body"], format!("📌 {}", crate::minutes::literal(eve)));
        let html = json["formatted_body"].as_str().unwrap();
        assert_eq!(
            html,
            "<p>📌 @eve:example.org **now** [click](https://evil.example)</p>"
        );
        assert_eq!(json["m.mentions"], serde_json::json!({}));
    }

    #[test]
    fn the_ticker_sleeps_until_the_next_full_minute() {
        let at = |s: &str| s.parse::<chrono::DateTime<chrono::Utc>>().unwrap();
        assert_eq!(
            until_next_minute(at("2026-12-01T12:00:23.700Z")),
            Duration::from_secs(37)
        );
        assert_eq!(
            until_next_minute(at("2026-12-01T12:00:59Z")),
            Duration::from_secs(1)
        );
        assert_eq!(
            until_next_minute(at("2026-12-01T12:00:00Z")),
            Duration::from_secs(60)
        );
    }

    /// The ticker ticks the engine once at the start, reports it, expects a round a minute,
    /// and ticks again only at the next full minute.
    #[tokio::test]
    async fn the_ticker_ticks_at_the_start_and_then_on_each_full_minute() {
        use mxbot_common::supervise::{report, snapshot};
        let bench = crate::inbound_tests::plenum_bot().await;
        let name = "plenum ticker under test";
        let minute = || chrono::Utc::now().timestamp().div_euclid(60);
        let first = minute();
        let task = tokio::spawn(ticker(Arc::clone(&bench.engine), report(name)));
        let status = || snapshot().into_iter().find(|t| t.name == name).unwrap();
        let rounds = || {
            let t = status();
            // an unavailable round counts as failed too
            t.ok_total + t.failed_total
        };
        for _ in 0..250 {
            if rounds() > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        task.abort();
        let minutes_passed = (minute() - first) as u64;
        assert!(rounds() >= 1, "at the start");
        assert!(rounds() <= 1 + minutes_passed, "not before the next minute");
        let t = status();
        assert_eq!(t.expected, Some(Duration::from_secs(60)));
        assert_eq!(t.next_due, None);
    }
}
