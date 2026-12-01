//! What reaches the bot from Matrix and what it does, against the mock homeserver: two
//! plenums' rooms (the kitchen's encrypted), another room, the bot's own room (by its alias),
//! a direct chat from an account on another server and an admin's direct chat.
//!
//! The wiki does not answer (nothing listens on its address): minutes are taken and marked
//! 📥, their copy waits for the next tick. What the tests read is the bot's state and what it
//! sent.

use std::{
    sync::Arc,
    sync::Mutex,
    time::{Duration, SystemTime},
};

use mxbot_common::{
    matrix_sdk::ruma::{
        events::AnySyncTimelineEvent, serde::Raw, MilliSecondsSinceUnixEpoch, OwnedEventId, RoomId,
        UserId,
    },
    testing::{deliver, events, sync_timeline, wiremock, Homeserver, Sent, BOT_USER},
    Bot,
};
use serde_json::{json, Value};

use crate::{
    config::{Access, Messages, Plenum, Publication},
    engine::Engine,
    linking::LinkDesk,
    outline::Outline,
    state::{State, Withdrawn},
    MatrixChat, OwnRoom, PlenumEngine,
};

const HOUSE: &str = "!house:example.org";
/// The kitchen's room: encrypted, as the bot's store knows from the sync.
const KITCHEN: &str = "!kitchen:example.org";
/// A room the bot is in that is no plenum's.
const OTHER: &str = "!other:example.org";
/// The bot's own room: `#bot:example.org` points at it.
const OWN: &str = "!own:example.org";
/// A direct chat from an account on another server (two members).
const STRANGER_DM: &str = "!stranger-dm:elsewhere.org";
const ADMIN_DM: &str = "!admin-dm:example.org";
const ADMIN: &str = "@admin:example.org";
const ALICE: &str = "@alice:example.org";
const BEN: &str = "@ben:example.org";
const BOB: &str = "@bob:example.org";
/// A `[members] keep` account: never taken as minutes by itself.
const KEEPER: &str = "@keeper:example.org";
const STRANGER: &str = "@anna:elsewhere.org";

const MINUTES: &str = "Protokoll\nAnwesend: Alice, Ben\nBeschluss: gelbe Tonnen\nTermin: Samstag";

pub(crate) struct Bench {
    pub server: Homeserver,
    pub bot: Bot,
    pub engine: Arc<PlenumEngine>,
    pub inbound: mxbot_common::dispatch::Inbound,
    /// How many of the server's sends the test has looked at.
    looked: Mutex<usize>,
    _dir: tempfile::TempDir,
}

pub(crate) fn room(id: &str) -> &RoomId {
    <&RoomId>::try_from(id).unwrap()
}

pub(crate) fn user(id: &str) -> &UserId {
    <&UserId>::try_from(id).unwrap()
}

pub(crate) fn eid(id: &str) -> OwnedEventId {
    OwnedEventId::try_from(id).unwrap()
}

/// Sent this many minutes ago (milliseconds since the epoch).
pub(crate) fn minutes_ago(minutes: u64) -> u64 {
    u64::from(MilliSecondsSinceUnixEpoch::now().0) - minutes * 60_000
}

/// An event from its JSON (`origin_server_ts` now unless it says).
pub(crate) fn raw(mut event: Value) -> Raw<AnySyncTimelineEvent> {
    if event.get("origin_server_ts").is_none() {
        event["origin_server_ts"] = json!(minutes_ago(0));
    }
    Raw::from_json(serde_json::value::to_raw_value(&event).unwrap())
}

fn message(id: &str, sender: &str, content: Value) -> Value {
    json!({"type": "m.room.message", "event_id": id, "sender": sender, "content": content})
}

/// A text message.
pub(crate) fn text(id: &str, sender: &str, body: &str) -> Raw<AnySyncTimelineEvent> {
    raw(message(
        id,
        sender,
        json!({"msgtype": "m.text", "body": body}),
    ))
}

/// A text message sent `minutes` ago.
pub(crate) fn old_text(
    id: &str,
    sender: &str,
    body: &str,
    minutes: u64,
) -> Raw<AnySyncTimelineEvent> {
    let mut event = message(id, sender, json!({"msgtype": "m.text", "body": body}));
    event["origin_server_ts"] = json!(minutes_ago(minutes));
    raw(event)
}

pub(crate) fn notice(id: &str, sender: &str, body: &str) -> Raw<AnySyncTimelineEvent> {
    raw(message(
        id,
        sender,
        json!({"msgtype": "m.notice", "body": body}),
    ))
}

/// `body` as a reply to `target` (with the quoted fallback clients put in front).
pub(crate) fn reply(id: &str, sender: &str, body: &str, target: &str) -> Raw<AnySyncTimelineEvent> {
    raw(message(
        id,
        sender,
        json!({"msgtype": "m.text", "body": format!("> <@someone:example.org> …\n\n{body}"),
               "m.relates_to": {"m.in_reply_to": {"event_id": target}}}),
    ))
}

/// An edit of `target` to `body`.
pub(crate) fn edit(id: &str, sender: &str, target: &str, body: &str) -> Raw<AnySyncTimelineEvent> {
    raw(message(
        id,
        sender,
        json!({"msgtype": "m.text", "body": format!("* {body}"),
               "m.new_content": {"msgtype": "m.text", "body": body},
               "m.relates_to": {"rel_type": "m.replace", "event_id": target}}),
    ))
}

/// A redaction of `target`, named in its content (room version 11) or, `old`, in the event.
pub(crate) fn redaction(
    id: &str,
    sender: &str,
    target: &str,
    old: bool,
) -> Raw<AnySyncTimelineEvent> {
    if old {
        raw(
            json!({"type": "m.room.redaction", "event_id": id, "sender": sender,
                   "redacts": target, "content": {}}),
        )
    } else {
        raw(
            json!({"type": "m.room.redaction", "event_id": id, "sender": sender,
                   "content": {"redacts": target}}),
        )
    }
}

pub(crate) fn reaction(
    id: &str,
    sender: &str,
    target: &str,
    key: &str,
) -> Raw<AnySyncTimelineEvent> {
    raw(
        json!({"type": "m.reaction", "event_id": id, "sender": sender,
               "content": {"m.relates_to": {"rel_type": "m.annotation", "event_id": target,
                                            "key": key}}}),
    )
}

fn plenum(key: &str, name: &str, room: &str) -> Plenum {
    Plenum {
        key: key.into(),
        name: name.into(),
        room: room.try_into().unwrap(),
        collection: "Plena".into(),
        calendar: format!("plenum-{key}"),
        prepare_days: 3,
        remind_minutes: 30,
        duration_minutes: 120,
        close_after_hours: 12,
        organizers: Default::default(),
        group: None,
        require_group: None,
        manage_room: true,
        access: Access::House,
        publication: Publication::Full,
        messages: Messages::All,
        room_settings: true,
        page_after_days: None,
    }
}

const SECURITY: &str = r#"
admin_users = ["@admin:example.org"]
allowed_rooms = "all"
[admin_dm]
require_encryption = false
"#;

/// The bot in the house's and the kitchen's rooms (minutes from the chat on, the kitchen's
/// room encrypted), another room, its own room, a stranger's direct chat and an admin's
/// direct chat, receiving as `main` does.
pub(crate) async fn plenum_bot() -> Bench {
    plenum_bot_with_ledger(None).await
}

/// [`plenum_bot`] whose ledger was made `since` (it ran then): a recovery hands over what came
/// after.
pub(crate) async fn plenum_bot_with_ledger(since: Option<SystemTime>) -> Bench {
    plenum_bot_with(since, false, true).await
}

/// [`plenum_bot`] with `[topics] pin_reaction = false`.
pub(crate) async fn plenum_bot_without_pins() -> Bench {
    plenum_bot_with(None, false, false).await
}

/// [`plenum_bot`] whose pipeline's clock goes with tokio's (for a test that waits for an event
/// to come again).
pub(crate) async fn plenum_bot_on_tokio_clock() -> Bench {
    plenum_bot_with(None, true, true).await
}

async fn plenum_bot_with(since: Option<SystemTime>, tokio_clock: bool, pins: bool) -> Bench {
    let server = Homeserver::new().await;
    let dir = tempfile::tempdir().unwrap();
    let security = mxbot_common::testing::security(SECURITY);
    let bot = server.start_bot(dir.path(), &security).await.unwrap();
    for joined in [HOUSE, KITCHEN, OTHER, OWN] {
        server.join(&bot, room(joined)).await;
    }
    // the stranger's chat first: the admin's sets `m.direct` to the admin's alone
    server
        .admin_dm(&bot, room(STRANGER_DM), user(STRANGER))
        .await;
    server.admin_dm(&bot, room(ADMIN_DM), user(ADMIN)).await;
    // the stranger's chat is private, as the server says (`!link` asks)
    let _ = server
        .private_state(room(STRANGER_DM), user(STRANGER))
        .await;
    sync_timeline(
        server.server(),
        &bot.client,
        room(KITCHEN),
        vec![events(room(KITCHEN), user(BOT_USER))
            .room_encryption()
            .event_id(eid("$encryption"))
            .into_raw_sync()],
    )
    .await;
    server.accept_sends().await;
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path_regex(r"/directory/room/"))
        .respond_with(
            wiremock::ResponseTemplate::new(200)
                .set_body_json(json!({"room_id": OWN, "servers": ["example.org"]})),
        )
        .mount(server.server().server())
        .await;

    let outline = Outline::new(
        "http://127.0.0.1:1",
        "http://127.0.0.1:1",
        "test-key",
        Duration::from_secs(2),
    )
    .unwrap();
    let mut engine = Engine::new(
        vec![
            plenum("house", "House plenum", HOUSE),
            plenum("kitchen", "Kitchen plenum", KITCHEN),
        ],
        "Europe/Berlin".parse().unwrap(),
        outline,
        MatrixChat::new(
            bot.client.clone(),
            bot.admin.admin_list().clone(),
            bot.privacy(),
        ),
        Default::default(),
        bot.admin.admin_list().clone(),
        State::default(),
        dir.path().join("state.json"),
    );
    engine.minutes.from_chat = true;
    engine.keep = [user(KEEPER).to_owned()].into();
    engine.pin_topics = pins;
    let engine = Arc::new(engine);
    let link_desk = Arc::new(LinkDesk::new(
        Some(b"test-key".to_vec()),
        "example.org",
        None,
    ));
    let own_room = Arc::new(OwnRoom::of(&bot.user_id));
    if let Some(since) = since {
        crate::inbound(&bot, &engine, &link_desk, &own_room)
            .clock(move || since)
            .start()
            .await
            .unwrap()
            .abort();
    }
    let mut inbound = crate::inbound(&bot, &engine, &link_desk, &own_room);
    if tokio_clock {
        let (base, start) = (SystemTime::now(), tokio::time::Instant::now());
        inbound = inbound.clock(move || base + start.elapsed());
    }
    let inbound = inbound.start().await.unwrap();
    Bench {
        server,
        bot,
        engine,
        inbound,
        looked: Mutex::new(0),
        _dir: dir,
    }
}

impl Bench {
    /// `events` in `room`, one sync, handled.
    pub async fn deliver(&self, room_id: &str, events: Vec<Raw<AnySyncTimelineEvent>>) {
        deliver(
            self.server.server(),
            &self.bot.client,
            &self.inbound,
            room(room_id),
            events,
        )
        .await;
    }

    /// What the bot sent since the last look, one line each: `<room> <what>`.
    pub async fn sends(&self) -> Vec<String> {
        let all = self.server.sent().await;
        let mut looked = self.looked.lock().unwrap();
        let new = all[*looked..].iter().map(describe).collect();
        *looked = all.len();
        new
    }

    /// The minutes taken for plenum `key`: `<event> <sender>: <text>`, `(deleted)` or
    /// `(undone)` at the end when withdrawn; in the order taken.
    pub async fn minutes(&self, key: &str) -> Vec<String> {
        let st = self.engine.state.lock().await;
        let Some(pm) = st.minutes.plenums.get(key) else {
            return Vec::new();
        };
        let mut all: Vec<_> = pm
            .filings
            .values()
            .flat_map(|f| f.messages.iter())
            .collect();
        all.sort_by_key(|t| t.posted_at);
        all.iter()
            .map(|t| {
                let by = match &t.taken_by {
                    Some(by) => format!(" (taken by {by})"),
                    None => String::new(),
                };
                let withdrawn = match t.withdrawn {
                    Some(Withdrawn::Deleted) => " (deleted)",
                    Some(Withdrawn::Undone) => " (undone)",
                    Some(_) => " (withdrawn)",
                    None => "",
                };
                format!(
                    "{} {}{by}: {}{withdrawn}",
                    t.event,
                    t.sender,
                    t.text.replace('\n', " / ")
                )
            })
            .collect()
    }

    /// The topics waiting for the next protocol of plenum `key`: `<text> (<by>)`.
    pub async fn pending_tops(&self, key: &str) -> Vec<String> {
        let st = self.engine.state.lock().await;
        st.plenums
            .get(key)
            .map(|ps| {
                (ps.pending_tops.iter())
                    .map(|t| format!("{} ({})", t.text, t.by))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The server has `event` (its JSON) in `room_id`: what `GET …/event/<id>` answers.
    pub async fn holds(&self, room_id: &str, event: Value) {
        let id = event["event_id"]
            .as_str()
            .unwrap()
            .trim_start_matches('$')
            .to_owned();
        let mut event = event;
        event["room_id"] = json!(room_id);
        if event.get("origin_server_ts").is_none() {
            event["origin_server_ts"] = json!(minutes_ago(0));
        }
        wiremock::Mock::given(wiremock::matchers::method("GET"))
            .and(wiremock::matchers::path_regex(format!(
                r"/event/(%24|\$){id}[^/]*$"
            )))
            .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(event))
            .mount(self.server.server().server())
            .await;
    }
}

fn label(room_id: &RoomId) -> &'static str {
    match room_id.as_str() {
        HOUSE => "house",
        KITCHEN => "kitchen",
        OTHER => "other",
        OWN => "own",
        STRANGER_DM => "stranger-dm",
        ADMIN_DM => "admin-dm",
        _ => "elsewhere",
    }
}

fn describe(sent: &Sent) -> String {
    let room = label(&sent.room);
    match sent.event_type.as_str() {
        "m.reaction" => format!(
            "{room} react {} on {}",
            sent.key().unwrap_or_default(),
            sent.relates_to().unwrap_or_default()
        ),
        "m.room.redaction" => format!("{room} redact {}", sent.redacts().unwrap_or_default()),
        "m.room.message" => match sent.in_reply_to() {
            Some(to) => format!("{room} reply to {to}: {}", sent.first_line()),
            None => format!("{room} say {}", sent.first_line()),
        },
        other => format!("{room} {other}"),
    }
}

/// The first line of `!plenum help`.
fn help_line() -> String {
    crate::engine::help(true).lines().next().unwrap().to_owned()
}

#[tokio::test]
async fn what_is_taken_as_minutes_followed_and_withdrawn_and_what_not() {
    let bench = plenum_bot().await;
    let minutes = text("$minutes", ALICE, MINUTES);
    bench.deliver(HOUSE, vec![minutes.clone()]).await;
    assert_eq!(
        bench.minutes("house").await,
        [format!(
            "$minutes {ALICE}: {}",
            MINUTES.replace('\n', " / ")
        )]
    );
    assert_eq!(bench.sends().await, ["house react 📥 on $minutes"]);

    // nothing for: the same event again, the bot's own minutes, a notice, a keep account's,
    // minutes in a room that is no plenum's, a reaction on the minutes
    bench
        .deliver(
            HOUSE,
            vec![
                minutes,
                text("$own", BOT_USER, &MINUTES.replace("gelbe", "rote")),
                notice("$notice", ALICE, &MINUTES.replace("gelbe", "grüne")),
                text("$keeper", KEEPER, &MINUTES.replace("gelbe", "blaue")),
                reaction("$tap", BEN, "$minutes", "👍"),
            ],
        )
        .await;
    bench
        .deliver(
            OTHER,
            vec![text("$elsewhere", ALICE, &MINUTES.replace("gelbe", "lila"))],
        )
        .await;
    assert_eq!(bench.minutes("house").await.len(), 1);
    assert_eq!(bench.sends().await, Vec::<String>::new());

    // minutes whatever their age (the bot was away); in clear text in the kitchen's
    // encrypted room too (plenum asks for no encryption)
    let two_days = MINUTES.replace("gelbe", "graue");
    bench
        .deliver(
            HOUSE,
            vec![old_text("$two-days", BEN, &two_days, 2 * 24 * 60)],
        )
        .await;
    let kitchen = MINUTES.replace("gelbe", "Spülmaschine");
    bench
        .deliver(
            KITCHEN,
            vec![
                text("$kitchen", ALICE, &kitchen),
                reaction("$kitchen-tap", BEN, "$kitchen", "👍"),
            ],
        )
        .await;
    assert_eq!(
        bench.minutes("house").await,
        [
            format!("$two-days {BEN}: {}", two_days.replace('\n', " / ")),
            format!("$minutes {ALICE}: {}", MINUTES.replace('\n', " / ")),
        ]
    );
    assert_eq!(
        bench.minutes("kitchen").await,
        [format!(
            "$kitchen {ALICE}: {}",
            kitchen.replace('\n', " / ")
        )]
    );
    assert_eq!(
        bench.sends().await,
        [
            "house react 📥 on $two-days",
            "kitchen react 📥 on $kitchen"
        ]
    );

    // an edit by its sender: the minutes follow it (its new text, not the "* " fallback); by
    // someone else: left alone; an edit that makes a message minutes: taken under its ID
    let edited = MINUTES.replace("gelbe", "blaue");
    bench
        .holds(
            HOUSE,
            json!({"type": "m.room.message", "event_id": "$draft",
                              "sender": BEN, "content": {"msgtype": "m.text", "body": "Notizen"}}),
        )
        .await;
    let draft_now = MINUTES.replace("gelbe", "braune");
    bench
        .deliver(
            HOUSE,
            vec![
                edit("$edit", ALICE, "$minutes", &edited),
                edit(
                    "$bens-edit",
                    BEN,
                    "$minutes",
                    "Protokoll\nganz anders\nx\ny",
                ),
                text("$draft", BEN, "Notizen"),
                edit("$draft-edit", BEN, "$draft", &draft_now),
            ],
        )
        .await;
    assert_eq!(
        bench.minutes("house").await,
        [
            format!("$two-days {BEN}: {}", two_days.replace('\n', " / ")),
            format!("$minutes {ALICE}: {}", edited.replace('\n', " / ")),
            format!("$draft {BEN}: {}", draft_now.replace('\n', " / ")),
        ]
    );
    assert_eq!(bench.sends().await, ["house react 📥 on $draft"]);

    // deleted in the room, either shape of redaction: withdrawn; a redaction in a room that
    // is no plenum's, of the same ID: nothing
    bench
        .deliver(
            OTHER,
            vec![redaction("$elsewhere-gone", ALICE, "$two-days", false)],
        )
        .await;
    assert!(!bench.minutes("house").await[0].ends_with("(deleted)"));
    bench
        .deliver(
            HOUSE,
            vec![
                redaction("$gone", ALICE, "$minutes", false),
                redaction("$gone-old", BEN, "$two-days", true),
            ],
        )
        .await;
    assert_eq!(
        bench.minutes("house").await,
        [
            format!(
                "$two-days {BEN}: {} (deleted)",
                two_days.replace('\n', " / ")
            ),
            format!(
                "$minutes {ALICE}: {} (deleted)",
                edited.replace('\n', " / ")
            ),
            format!("$draft {BEN}: {}", draft_now.replace('\n', " / ")),
        ]
    );
}

/// Alice's note `$notes`, as the server holds it.
async fn alices_notes(bench: &Bench) {
    bench
        .holds(
            HOUSE,
            json!({"type": "m.room.message", "event_id": "$notes", "sender": ALICE,
                   "content": {"msgtype": "m.text", "body": "Notizen"}}),
        )
        .await;
    bench
        .deliver(HOUSE, vec![text("$notes", ALICE, "Notizen")])
        .await;
}

/// An edit counts only by the sender of the message it edits (the server refuses no other's,
/// clients do not show it): Ben's edit makes no minutes of Alice's message, hers does.
#[tokio::test]
async fn an_edit_by_another_makes_no_minutes_of_a_message() {
    let bench = plenum_bot().await;
    alices_notes(&bench).await;
    bench
        .deliver(HOUSE, vec![edit("$bens-edit", BEN, "$notes", MINUTES)])
        .await;
    assert_eq!(bench.minutes("house").await, Vec::<String>::new());
    assert_eq!(bench.sends().await, Vec::<String>::new());

    bench
        .deliver(HOUSE, vec![edit("$alices-edit", ALICE, "$notes", MINUTES)])
        .await;
    assert_eq!(
        bench.minutes("house").await,
        [format!("$notes {ALICE}: {}", MINUTES.replace('\n', " / "))]
    );
    assert_eq!(bench.sends().await, ["house react 📥 on $notes"]);
}

/// While on, `/event` answers 503 (a homeserver restarting); above every other answer.
#[derive(Clone, Default)]
pub(crate) struct EventsDown(pub(crate) Arc<std::sync::atomic::AtomicBool>);

impl wiremock::Match for EventsDown {
    fn matches(&self, request: &wiremock::Request) -> bool {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
            && request.method.as_str() == "GET"
            && request.url.path().contains("/event/")
    }
}

/// An edit that would make minutes of a message whose sender the server cannot say yet: taken
/// once it can (before: taken without asking).
#[tokio::test]
async fn an_edit_whose_original_the_server_cannot_show_yet_makes_minutes_once_it_can() {
    let bench = plenum_bot_on_tokio_clock().await;
    alices_notes(&bench).await;
    let down = EventsDown::default();
    down.0.store(true, std::sync::atomic::Ordering::SeqCst);
    wiremock::Mock::given(down.clone())
        .respond_with(mxbot_common::testing::matrix_error(503, "M_UNKNOWN"))
        .with_priority(1)
        .mount(bench.server.server().server())
        .await;
    bench
        .holds(
            HOUSE,
            json!({"type": "m.room.message", "event_id": "$alices-edit", "sender": ALICE,
                   "content": {"msgtype": "m.text", "body": format!("* {MINUTES}"),
                               "m.new_content": {"msgtype": "m.text", "body": MINUTES},
                               "m.relates_to": {"rel_type": "m.replace", "event_id": "$notes"}}}),
        )
        .await;
    bench
        .deliver(HOUSE, vec![edit("$alices-edit", ALICE, "$notes", MINUTES)])
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(bench.minutes("house").await, Vec::<String>::new());

    down.0.store(false, std::sync::atomic::Ordering::SeqCst);
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(31)).await;
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    tokio::time::resume();
    let mut minutes = Vec::new();
    for _ in 0..100 {
        minutes = bench.minutes("house").await;
        if !minutes.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        minutes,
        [format!("$notes {ALICE}: {}", MINUTES.replace('\n', " / "))]
    );
}

#[tokio::test]
async fn from_the_admins_chat_only_their_commands_count() {
    let bench = plenum_bot().await;
    bench
        .holds(
            ADMIN_DM,
            json!({"type": "m.room.message", "event_id": "$dm-minutes", "sender": ADMIN,
                   "content": {"msgtype": "m.text", "body": MINUTES}}),
        )
        .await;
    // minutes, their edit and a 📌 from the admin's chat: nothing taken, nothing said
    bench
        .deliver(
            ADMIN_DM,
            vec![
                text("$dm-minutes", ADMIN, MINUTES),
                edit(
                    "$dm-edit",
                    ADMIN,
                    "$dm-minutes",
                    &format!("{MINUTES}\nmehr"),
                ),
                reaction("$dm-pin", ADMIN, "$dm-minutes", "📌"),
            ],
        )
        .await;
    assert_eq!(bench.minutes("house").await, Vec::<String>::new());
    assert_eq!(bench.pending_tops("house").await, Vec::<String>::new());
    assert_eq!(bench.sends().await, Vec::<String>::new());
    // their commands are answered there, the console's by the console
    bench
        .deliver(ADMIN_DM, vec![text("$dm-help", ADMIN, "!plenum help")])
        .await;
    assert_eq!(
        bench.sends().await,
        [format!("admin-dm say {}", help_line())]
    );
    bench
        .deliver(ADMIN_DM, vec![text("$dm-status", ADMIN, "!admin status")])
        .await;
    let sent = bench.sends().await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].starts_with("admin-dm say 🤖"), "{sent:?}");
}

#[tokio::test]
async fn which_commands_are_answered_where() {
    let bench = plenum_bot().await;
    let help = help_line();
    // a plenum's room, the bot's own room, the admin's direct chat
    bench
        .deliver(HOUSE, vec![text("$help", ALICE, "!plenum help")])
        .await;
    bench
        .deliver(OWN, vec![text("$own-help", ALICE, "!Plenum help")])
        .await;
    bench
        .deliver(ADMIN_DM, vec![text("$admin-help", ADMIN, "!plenum help")])
        .await;
    assert_eq!(
        bench.sends().await,
        [
            format!("house say {help}"),
            format!("own say {help}"),
            format!("admin-dm say {help}"),
        ]
    );

    // nothing for: another room, the stranger's chat, someone else in the admin's chat, a
    // command 20 minutes old, the bot's own, an edit to a command, a notice, a command in a
    // reply's fallback only
    bench
        .deliver(OTHER, vec![text("$other", ALICE, "!plenum help")])
        .await;
    bench
        .deliver(
            STRANGER_DM,
            vec![text("$stranger", STRANGER, "!plenum help")],
        )
        .await;
    bench
        .deliver(ADMIN_DM, vec![text("$bob", BOB, "!plenum help")])
        .await;
    bench
        .deliver(
            HOUSE,
            vec![
                old_text("$stale", ALICE, "!plenum help", 20),
                text("$bots", BOT_USER, "!plenum help"),
                edit("$help-edit", ALICE, "$help", "!plenum help"),
                notice("$notice", ALICE, "!plenum help"),
                reply("$quoting", ALICE, "danke", "$help"),
            ],
        )
        .await;
    assert_eq!(bench.sends().await, Vec::<String>::new());

    // `!link` anywhere: with the code in a direct chat from another server, else where to ask;
    // not when it is 20 minutes old
    bench
        .deliver(STRANGER_DM, vec![text("$link", STRANGER, "!link anna")])
        .await;
    bench
        .deliver(HOUSE, vec![text("$house-link", ALICE, "!link alice")])
        .await;
    bench
        .deliver(OTHER, vec![text("$other-link", BOB, "!LINK bob")])
        .await;
    bench
        .deliver(
            STRANGER_DM,
            vec![old_text("$old-link", STRANGER, "!link anna", 20)],
        )
        .await;
    let sent = bench.sends().await;
    assert_eq!(sent.len(), 3, "{sent:?}");
    assert!(sent[0].starts_with("stranger-dm say 🔗"), "{sent:?}");
    assert!(
        sent[1].starts_with("house say 🔒 `!link` bitte nur"),
        "{sent:?}"
    );
    assert!(
        sent[2].starts_with("other say 🔒 `!link` bitte nur"),
        "{sent:?}"
    );

    // the console answers its own commands; one of the bot's from the admin in a plenum's
    // room is answered there as anyone's
    bench
        .deliver(ADMIN_DM, vec![text("$status", ADMIN, "!admin status")])
        .await;
    let sent = bench.sends().await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].starts_with("admin-dm say "), "{sent:?}");
    assert!(!sent[0].contains(&help), "{sent:?}");
    bench
        .deliver(HOUSE, vec![text("$members", ADMIN, "!members")])
        .await;
    assert_eq!(
        bench.sends().await,
        ["house say ⛔ `!members` works in an admin's direct chat with me only."]
    );
}

#[tokio::test]
async fn minutes_and_topics_from_commands_and_their_answers() {
    let bench = plenum_bot().await;
    // `!minutes` as the answer to a message: that message is minutes, taken by who answered
    let notes =
        "Notizen vom Treffen\nBeschluss: Kellerputz am Samstag\nAnwesend: alle\nEnde 21 Uhr";
    bench
        .holds(
            HOUSE,
            json!({"type": "m.room.message", "event_id": "$notes", "sender": ALICE,
                             "content": {"msgtype": "m.text", "body": notes}}),
        )
        .await;
    bench
        .deliver(
            HOUSE,
            vec![
                text("$notes", ALICE, notes),
                reply("$take", BEN, "!minutes", "$notes"),
            ],
        )
        .await;
    assert_eq!(
        bench.minutes("house").await,
        [format!(
            "$notes {ALICE} (taken by {BEN}): {}",
            notes.replace('\n', " / ")
        )]
    );
    let sent = bench.sends().await;
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[0], "house react 📥 on $notes", "{sent:?}");
    assert!(sent[1].starts_with("house say 📥"), "{sent:?}");

    // `!minutes` with the minutes in it; one 20 minutes old is no command, and no minutes
    let own = "Protokoll vom Küchentreffen\nBeschluss: neue Schwämme\nAnwesend: Ben\nEnde";
    bench
        .deliver(
            HOUSE,
            vec![
                text("$with-text", BEN, &format!("!minutes\n{own}")),
                old_text("$stale", BEN, &format!("!minutes\n{own} (alt)"), 20),
            ],
        )
        .await;
    let minutes = bench.minutes("house").await;
    assert_eq!(minutes.len(), 2, "{minutes:?}");
    assert!(
        minutes[1].starts_with(&format!("$with-text {BEN}")),
        "{minutes:?}"
    );

    assert_eq!(
        bench.sends().await,
        [
            "house react 📥 on $with-text",
            "house say 📥 Noted. The wiki does not answer just now: the minutes are filed as soon as it does.",
        ]
    );

    // `!minutes undo` as the answer to them: withdrawn
    bench
        .holds(
            HOUSE,
            json!({"type": "m.room.message", "event_id": "$with-text", "sender": BEN,
                             "content": {"msgtype": "m.text", "body": format!("!minutes\n{own}")}}),
        )
        .await;
    bench
        .deliver(
            HOUSE,
            vec![reply("$undo", BEN, "!minutes undo", "$with-text")],
        )
        .await;
    let minutes = bench.minutes("house").await;
    assert!(minutes[1].ends_with("(undone)"), "{minutes:?}");
    // (its 📥 goes with the next filing, once the wiki answers)
    assert_eq!(
        bench.sends().await,
        ["house say ↩\u{fe0f} Withdrawn: that message is no longer filed as minutes."]
    );

    // `!top` as the answer to a message: that message is the topic, by its author
    bench
        .holds(
            HOUSE,
            json!({"type": "m.room.message", "event_id": "$idea", "sender": ALICE,
                             "content": {"msgtype": "m.text", "body": "Fahrradkeller aufräumen"}}),
        )
        .await;
    bench
        .deliver(
            HOUSE,
            vec![
                text("$idea", ALICE, "Fahrradkeller aufräumen"),
                reply("$top", BEN, "!top", "$idea"),
                text("$own-top", BEN, "!top Mülltonnen"),
                old_text("$stale-top", BEN, "!top Zu spät", 25 * 60),
            ],
        )
        .await;
    assert_eq!(
        bench.pending_tops("house").await,
        ["Fahrradkeller aufräumen (alice)", "Mülltonnen (ben)"]
    );
    let sent = bench.sends().await;
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(sent.iter().all(|s| s.starts_with("house say ")), "{sent:?}");
}

/// `!minutes` as the answer to a message takes the message as it reads now: its sender's latest
/// edit to text (another's edit, an edit to a notice and an older edit do not count); when the
/// server does not list its edits, as it was sent.
#[tokio::test]
async fn minutes_by_answer_read_as_the_senders_latest_edit() {
    let bench = plenum_bot().await;
    let at = minutes_ago(5);
    let edit_of = |id: &str, sender: &str, after: u64, msgtype: &str, body: &str| {
        json!({"type": "m.room.message", "event_id": id, "sender": sender, "room_id": HOUSE,
               "origin_server_ts": at + after,
               "content": {"msgtype": msgtype, "body": format!("* {body}"),
                           "m.new_content": {"msgtype": msgtype, "body": body},
                           "m.relates_to": {"rel_type": "m.replace", "event_id": "$notes"}}})
    };
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path_regex(
            r"/relations/(%24|\$)notes/m\.replace",
        ))
        .respond_with(
            wiremock::ResponseTemplate::new(200).set_body_json(json!({"chunk": [
                edit_of("$bens-edit", BEN, 9_000, "m.text", "Bens Fassung"),
                edit_of("$as-notice", ALICE, 3_000, "m.notice", "Als Hinweis"),
                edit_of("$first", ALICE, 1_000, "m.text", "Protokoll, erste Fassung"),
                edit_of("$second", ALICE, 2_000, "m.text", "Protokoll, zweite Fassung"),
            ]})),
        )
        .mount(bench.server.server().server())
        .await;
    bench
        .holds(
            HOUSE,
            json!({"type": "m.room.message", "event_id": "$notes", "sender": ALICE,
                   "content": {"msgtype": "m.text", "body": "Notizen"}}),
        )
        .await;
    bench
        .deliver(
            HOUSE,
            vec![
                text("$notes", ALICE, "Notizen"),
                reply("$take", BEN, "!minutes", "$notes"),
            ],
        )
        .await;
    assert_eq!(
        bench.minutes("house").await,
        [format!(
            "$notes {ALICE} (taken by {BEN}): Protokoll, zweite Fassung"
        )]
    );

    // the server does not list the edits of another message: taken as it was sent
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path_regex(r"/relations/(%24|\$)draft/"))
        .respond_with(mxbot_common::testing::matrix_error(403, "M_FORBIDDEN"))
        .mount(bench.server.server().server())
        .await;
    bench
        .holds(
            HOUSE,
            json!({"type": "m.room.message", "event_id": "$draft", "sender": ALICE,
                   "content": {"msgtype": "m.text", "body": "Entwurf"}}),
        )
        .await;
    bench
        .deliver(
            HOUSE,
            vec![
                text("$draft", ALICE, "Entwurf"),
                reply("$take-draft", BEN, "!minutes", "$draft"),
            ],
        )
        .await;
    let minutes = bench.minutes("house").await;
    assert_eq!(
        minutes.last().unwrap(),
        &format!("$draft {ALICE} (taken by {BEN}): Entwurf"),
        "{minutes:?}"
    );
}

/// The sender's latest edit is found on a later page of the edits too (before: only the first
/// page was read, and a message whose first page held only another's edits counted as sent).
#[tokio::test]
async fn minutes_by_answer_read_the_senders_edit_from_a_later_page() {
    let bench = plenum_bot().await;
    let at = minutes_ago(5);
    let edit_of = |id: &str, sender: &str, after: u64, body: &str| {
        json!({"type": "m.room.message", "event_id": id, "sender": sender, "room_id": HOUSE,
               "origin_server_ts": at + after,
               "content": {"msgtype": "m.text", "body": format!("* {body}"),
                           "m.new_content": {"msgtype": "m.text", "body": body},
                           "m.relates_to": {"rel_type": "m.replace", "event_id": "$paged"}}})
    };
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path_regex(r"/relations/(%24|\$)paged/"))
        .and(wiremock::matchers::query_param("from", "page-2"))
        .respond_with(
            wiremock::ResponseTemplate::new(200).set_body_json(json!({"chunk": [
                edit_of("$alices-edit", ALICE, 1_000, "Protokoll, letzte Fassung"),
            ]})),
        )
        .with_priority(1)
        .mount(bench.server.server().server())
        .await;
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path_regex(r"/relations/(%24|\$)paged/"))
        .respond_with(
            wiremock::ResponseTemplate::new(200).set_body_json(json!({"chunk": [
                edit_of("$bens-edit", BEN, 2_000, "Bens Fassung"),
            ], "next_batch": "page-2"})),
        )
        .with_priority(2)
        .mount(bench.server.server().server())
        .await;
    bench
        .holds(
            HOUSE,
            json!({"type": "m.room.message", "event_id": "$paged", "sender": ALICE,
                   "content": {"msgtype": "m.text", "body": "Notizen"}}),
        )
        .await;
    bench
        .deliver(
            HOUSE,
            vec![
                text("$paged", ALICE, "Notizen"),
                reply("$take-paged", BEN, "!minutes", "$paged"),
            ],
        )
        .await;
    assert_eq!(
        bench.minutes("house").await,
        [format!(
            "$paged {ALICE} (taken by {BEN}): Protokoll, letzte Fassung"
        )]
    );
}

#[tokio::test]
async fn a_command_the_server_sends_twice_is_answered_once() {
    let bench = plenum_bot().await;
    let help = text("$help", ALICE, "!plenum help");
    bench.deliver(HOUSE, vec![help.clone()]).await;
    bench.deliver(HOUSE, vec![help]).await;
    assert_eq!(bench.sends().await, [format!("house say {}", help_line())]);
}

#[tokio::test]
async fn a_topic_sent_while_the_bot_was_away_is_taken_within_a_day_and_no_other_command() {
    let bench =
        plenum_bot_with_ledger(Some(SystemTime::now() - Duration::from_secs(3 * 24 * 3600))).await;
    // the first sync after a stop: what came meanwhile, as it happened
    bench
        .deliver(
            HOUSE,
            vec![
                old_text("$top-late", BEN, "!top Fahrräder", 3 * 60),
                old_text("$help-late", ALICE, "!plenum help", 3 * 60),
                old_text("$top-stale", BEN, "!top Zu spät", 25 * 60),
            ],
        )
        .await;
    // a gap in the sync, read back
    let in_gap = |id: &str, body: &str, minutes: u64| {
        let mut event = message(id, BEN, json!({"msgtype": "m.text", "body": body}));
        event["origin_server_ts"] = json!(minutes_ago(minutes));
        event["room_id"] = json!(HOUSE);
        event
    };
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path_regex(r"/rooms/[^/]+/messages$"))
        .and(wiremock::matchers::query_param("from", "before-the-gap"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(json!({
            "start": "before-the-gap",
            "chunk": [
                in_gap("$top-gap", "!top Waschküche", 60),
                in_gap("$set-gap", "!plenum help", 60),
            ],
        })))
        .mount(bench.server.server().server())
        .await;
    mxbot_common::testing::deliver_after_gap(
        bench.server.server(),
        &bench.bot.client,
        &bench.inbound,
        room(HOUSE),
        "before-the-gap",
        vec![],
    )
    .await;
    assert_eq!(
        bench.pending_tops("house").await,
        ["Fahrräder (ben)", "Waschküche (ben)"]
    );
    let sent = bench.sends().await;
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(
        sent.iter().all(|s| s.starts_with("house say 📝 Noted")),
        "{sent:?}"
    );
}

#[tokio::test]
async fn the_bots_edits_go_to_its_message_with_the_engines_transactions_and_ping_nobody() {
    use crate::engine::Chat as _;
    let bench = plenum_bot().await;
    let chat = &bench.engine.chat;
    let edit =
        |text: &'static str, txn: &'static str| chat.edit(room(HOUSE), "$link-before", text, txn);
    edit("📋 **moved**", "plenum-edit-$link-before-1")
        .await
        .unwrap();
    // the same again (a restart before the engine kept it): the same transaction
    edit("📋 **moved**", "plenum-edit-$link-before-1")
        .await
        .unwrap();
    edit("📋 cancelled", "plenum-edit-$link-before-2")
        .await
        .unwrap();
    // a room the bot is not in: an error, the engine tries again
    assert!(chat
        .edit(
            room("!nowhere:example.org"),
            "$link-before",
            "x",
            "plenum-edit-x"
        )
        .await
        .is_err());

    let mut txns: Vec<String> = (bench.server.requests_to("/send/m.room.message/").await)
        .iter()
        .map(|r| r.url.path().rsplit('/').next().unwrap().replace("%24", "$"))
        .collect();
    txns.dedup();
    assert_eq!(
        txns,
        ["plenum-edit-$link-before-1", "plenum-edit-$link-before-2"]
    );
    let sent = bench.server.sent().await;
    for edit in &sent {
        assert_eq!(
            edit.content["m.relates_to"],
            json!({"rel_type": "m.replace", "event_id": "$link-before"})
        );
        assert_eq!(edit.content["m.mentions"], json!({}));
        assert_eq!(edit.content["m.new_content"]["m.mentions"], json!({}));
    }
    assert_eq!(sent[0].content["body"], "* 📋 **moved**");
    assert_eq!(
        sent[0].content["m.new_content"]["formatted_body"],
        "<p>📋 <strong>moved</strong></p>"
    );
    assert_eq!(
        sent.last().unwrap().content["m.new_content"]["body"],
        "📋 cancelled"
    );
}

#[tokio::test]
async fn an_edit_to_the_text_the_message_shows_already_is_not_sent() {
    use crate::engine::Chat as _;
    let bench = plenum_bot().await;
    let chat = &bench.engine.chat;
    chat.edit(room(HOUSE), "$answer", "📥 Filed", "plenum-edit-$answer-1")
        .await
        .unwrap();
    // asked again with the next count (the engine could not keep the first): it shows that
    chat.edit(room(HOUSE), "$answer", "📥 Filed", "plenum-edit-$answer-2")
        .await
        .unwrap();
    assert_eq!(bench.server.sent().await.len(), 1);
}

/// A notice for the admins goes into the admin's direct chat only (not the stranger's, not a
/// plenum's room), as Markdown, with the transaction ID `txn_for("{key}:{room}")` the engine's
/// key gives; without an admin's direct chat it is an error and goes nowhere.
#[tokio::test]
async fn a_notice_for_the_admins_goes_into_their_direct_chats_with_the_engines_key() {
    use crate::engine::Chat as _;
    let bench = plenum_bot().await;
    bench
        .engine
        .chat
        .tell_admins("**Held**: two removals", "members-hold:!r:1")
        .await
        .unwrap();
    let sent = bench.server.sent().await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].room.as_str(), ADMIN_DM);
    assert_eq!(
        sent[0].content,
        json!({"msgtype": "m.text", "body": "**Held**: two removals",
               "format": "org.matrix.custom.html",
               "formatted_body": "<p><strong>Held</strong>: two removals</p>",
               "m.mentions": {}})
    );
    let txns: Vec<String> = (bench.server.server().server().received_requests().await)
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.method.as_str() == "PUT" && r.url.path().contains("/send/"))
        .map(|r| r.url.path().rsplit('/').next().unwrap().to_owned())
        .collect();
    assert_eq!(
        txns,
        [mxbot_common::send::txn_for(&format!("members-hold:!r:1:{ADMIN_DM}")).to_string()]
    );

    // no admin with a direct chat: an error, nothing sent
    let nobody = MatrixChat::new(
        bench.bot.client.clone(),
        mxbot_common::admin::Admins::new([user("@nobody:example.org").to_owned()].into()),
        bench.bot.privacy(),
    );
    assert!(nobody
        .tell_admins("**Held**", "members-hold:!r:2")
        .await
        .is_err());
    assert_eq!(bench.server.sent().await.len(), 1);
}
