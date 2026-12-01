//! 📌 on a message in a plenum's room, against the mock homeserver (the bench of
//! `inbound_tests`): the message is a topic, as `!top` as a reply to it makes it.

use std::time::{Duration, SystemTime};

use mxbot_common::testing::{deliver_after_gap, wiremock, BOT_USER};
use serde_json::json;

use crate::inbound_tests::{
    minutes_ago, plenum_bot, plenum_bot_on_tokio_clock, plenum_bot_with_ledger,
    plenum_bot_without_pins, raw, reaction, reply, room, text, Bench, EventsDown,
};

const HOUSE: &str = "!house:example.org";
const KITCHEN: &str = "!kitchen:example.org";
const OTHER: &str = "!other:example.org";
const ADMIN_DM: &str = "!admin-dm:example.org";
const ADMIN: &str = "@admin:example.org";
const ALICE: &str = "@alice:example.org";
const BEN: &str = "@ben:example.org";

/// `!top`'s answer when the plenum has no meeting in the calendar yet.
const NO_MEETING: &str =
    "📝 Noted. House plenum has no meeting in the calendar yet; the topic goes onto the next page.";

/// `sender`'s message `id` in `room_id` with `body`, as the room had it and as the server
/// answers for it.
async fn said_in(bench: &Bench, room_id: &str, sender: &str, id: &str, body: &str) {
    bench
        .holds(
            room_id,
            json!({"type": "m.room.message", "event_id": id, "sender": sender,
                   "content": {"msgtype": "m.text", "body": body}}),
        )
        .await;
    bench.deliver(room_id, vec![text(id, sender, body)]).await;
    bench.sends().await;
}

/// Alice's message `id` in the house's room.
async fn alice_said(bench: &Bench, id: &str, body: &str) {
    said_in(bench, HOUSE, ALICE, id, body).await;
}

/// A 📌 (or `key`) from `sender` on `target`, sent `minutes` ago.
fn old_reaction(
    id: &str,
    sender: &str,
    target: &str,
    key: &str,
    minutes: u64,
) -> mxbot_common::matrix_sdk::ruma::serde::Raw<
    mxbot_common::matrix_sdk::ruma::events::AnySyncTimelineEvent,
> {
    raw(
        json!({"type": "m.reaction", "event_id": id, "sender": sender,
               "origin_server_ts": minutes_ago(minutes),
               "content": {"m.relates_to": {"rel_type": "m.annotation", "event_id": target,
                                            "key": key}}}),
    )
}

/// Switched off (`[topics] pin_reaction = false`) a 📌 does nothing, and `!top` as a reply
/// is what it was: the message it answers is the topic, by its author; without a meeting in
/// the calendar it waits, and the bot says so. The help has no line for 📌.
#[tokio::test]
async fn switched_off_a_pin_does_nothing_and_top_as_a_reply_is_as_before() {
    let bench = plenum_bot_without_pins().await;
    alice_said(&bench, "$idea", "Fahrradkeller aufräumen").await;

    bench
        .deliver(HOUSE, vec![reaction("$pin", BEN, "$idea", "📌")])
        .await;
    assert_eq!(bench.pending_tops("house").await, Vec::<String>::new());
    assert_eq!(bench.sends().await, Vec::<String>::new());

    bench
        .deliver(HOUSE, vec![reply("$top", BEN, "!top", "$idea")])
        .await;
    assert_eq!(
        bench.pending_tops("house").await,
        ["Fahrradkeller aufräumen (alice)"]
    );
    assert_eq!(bench.sends().await, [format!("house say {NO_MEETING}")]);

    // the same topic again: answered, not waiting twice (before: twice, two blocks on the page)
    bench
        .deliver(HOUSE, vec![reply("$top-again", ALICE, "!top", "$idea")])
        .await;
    assert_eq!(
        bench.pending_tops("house").await,
        ["Fahrradkeller aufräumen (alice)"]
    );
    assert_eq!(bench.sends().await, [format!("house say {NO_MEETING}")]);

    assert!(!crate::engine::help(false).contains('📌'));
    assert!(crate::engine::help(true)
        .contains("📌 on a message: the same as replying to it with `!top`\n"));
}

/// A 📌 makes the message a topic, by its author, with the answer `!top` as a reply gives,
/// in reply to the message (no plenum meeting planned here: the topic waits for the next page).
#[tokio::test]
async fn a_pin_makes_the_message_a_topic_with_the_answer_of_top() {
    let bench = plenum_bot().await;
    alice_said(&bench, "$idea", "Fahrradkeller aufräumen").await;

    bench
        .deliver(HOUSE, vec![reaction("$pin", BEN, "$idea", "📌")])
        .await;
    assert_eq!(
        bench.pending_tops("house").await,
        ["Fahrradkeller aufräumen (alice)"]
    );
    assert_eq!(
        bench.sends().await,
        [format!("house reply to $idea: {NO_MEETING}")]
    );
    // the answer is a plain message as `!top`'s, and pings nobody
    let sent = bench.server.sent().await;
    let answer = sent.last().unwrap();
    assert_eq!(answer.content["msgtype"], "m.text", "{:?}", answer.content);
    assert_eq!(
        answer.content["m.mentions"],
        json!({}),
        "{:?}",
        answer.content
    );

    // with a variation selector, as some clients send it
    alice_said(&bench, "$gate", "Hoftor reparieren").await;
    bench
        .deliver(
            HOUSE,
            vec![reaction("$pin-gate", BEN, "$gate", "📌\u{fe0f}")],
        )
        .await;
    assert_eq!(
        bench.pending_tops("house").await,
        [
            "Fahrradkeller aufräumen (alice)",
            "Hoftor reparieren (alice)"
        ]
    );
    assert_eq!(
        bench.sends().await,
        [format!("house reply to $gate: {NO_MEETING}")]
    );
}

/// One message is one topic: a second 📌 (another person's) and a `!top` for it add nothing;
/// the second 📌 says nothing, the `!top` is answered as always. A `!top` first, then a 📌:
/// the same.
#[tokio::test]
async fn one_message_is_one_topic_however_often_it_is_pinned_or_topped() {
    let bench = plenum_bot().await;
    alice_said(&bench, "$idea", "Fahrradkeller aufräumen").await;
    bench
        .deliver(
            HOUSE,
            vec![
                reaction("$pin-ben", BEN, "$idea", "📌"),
                reaction("$pin-alice", ALICE, "$idea", "📌"),
                reply("$top", BEN, "!top", "$idea"),
            ],
        )
        .await;
    assert_eq!(
        bench.pending_tops("house").await,
        ["Fahrradkeller aufräumen (alice)"]
    );
    assert_eq!(
        bench.sends().await,
        [
            format!("house reply to $idea: {NO_MEETING}"),
            format!("house say {NO_MEETING}"),
        ]
    );

    alice_said(&bench, "$other-idea", "Kompost").await;
    bench
        .deliver(
            HOUSE,
            vec![
                reply("$top-first", BEN, "!top", "$other-idea"),
                reaction("$pin-after", BEN, "$other-idea", "📌"),
            ],
        )
        .await;
    assert_eq!(
        bench.pending_tops("house").await,
        ["Fahrradkeller aufräumen (alice)", "Kompost (alice)"]
    );
    assert_eq!(bench.sends().await, [format!("house say {NO_MEETING}")]);
}

/// What is no `!top` is no 📌 either: not in a room that is no plenum's, not from an admin's
/// direct chat, not on media; not the bot's own 📌 nor a 📌 on the bot's own message, and no
/// other reaction. A room with two plenums answers as `!top` without a key does there.
#[tokio::test]
async fn a_pin_counts_where_and_on_what_top_as_a_reply_would() {
    let bench = plenum_bot().await;
    said_in(&bench, OTHER, ALICE, "$elsewhere", "Fahrräder").await;
    said_in(&bench, ADMIN_DM, ADMIN, "$admins", "Fahrräder").await;
    said_in(&bench, HOUSE, BOT_USER, "$bots", "📋 House plenum: Sunday").await;
    bench
        .holds(
            HOUSE,
            json!({"type": "m.room.message", "event_id": "$photo", "sender": ALICE,
                   "content": {"msgtype": "m.image", "body": "keller.jpg",
                               "url": "mxc://example.org/keller"}}),
        )
        .await;
    alice_said(&bench, "$idea", "Fahrradkeller aufräumen").await;
    bench
        .deliver(OTHER, vec![reaction("$p1", BEN, "$elsewhere", "📌")])
        .await;
    bench
        .deliver(ADMIN_DM, vec![reaction("$p2", ADMIN, "$admins", "📌")])
        .await;
    bench
        .deliver(
            HOUSE,
            vec![
                reaction("$p3", BEN, "$bots", "📌"),
                reaction("$p4", BEN, "$photo", "📌"),
                reaction("$p5", BOT_USER, "$idea", "📌"),
                reaction("$p6", BEN, "$idea", "👍"),
                reaction("$p7", BEN, "$idea", "📍"),
            ],
        )
        .await;
    assert_eq!(bench.pending_tops("house").await, Vec::<String>::new());
    assert_eq!(bench.sends().await, Vec::<String>::new());
}

/// A 📌 sent while the bot was away counts as a `!top` would: up to a day old, from the first
/// sync after a stop and from a gap in the sync read back; older, it is history.
#[tokio::test]
async fn a_pin_sent_while_the_bot_was_away_is_taken_within_a_day_as_a_top_is() {
    let bench =
        plenum_bot_with_ledger(Some(SystemTime::now() - Duration::from_secs(3 * 24 * 3600))).await;
    for (id, body) in [
        ("$late", "Fahrräder"),
        ("$stale", "Zu spät"),
        ("$gap", "Waschküche"),
    ] {
        bench
            .holds(
                HOUSE,
                json!({"type": "m.room.message", "event_id": id, "sender": ALICE,
                       "origin_server_ts": minutes_ago(26 * 60),
                       "content": {"msgtype": "m.text", "body": body}}),
            )
            .await;
    }
    // the first sync after a stop: what came meanwhile, as it happened
    bench
        .deliver(
            HOUSE,
            vec![
                old_reaction("$pin-late", BEN, "$late", "📌", 3 * 60),
                old_reaction("$pin-stale", BEN, "$stale", "📌", 25 * 60),
            ],
        )
        .await;
    // a gap in the sync, read back
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path_regex(r"/rooms/[^/]+/messages$"))
        .and(wiremock::matchers::query_param("from", "before-the-gap"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(json!({
            "start": "before-the-gap",
            "chunk": [{"type": "m.reaction", "event_id": "$pin-gap", "sender": BEN,
                       "room_id": HOUSE, "origin_server_ts": minutes_ago(60),
                       "content": {"m.relates_to": {"rel_type": "m.annotation",
                                                    "event_id": "$gap", "key": "📌"}}}],
        })))
        .mount(bench.server.server().server())
        .await;
    deliver_after_gap(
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
        ["Fahrräder (alice)", "Waschküche (alice)"]
    );
    assert_eq!(
        bench.sends().await,
        [
            format!("house reply to $late: {NO_MEETING}"),
            format!("house reply to $gap: {NO_MEETING}"),
        ]
    );
}

/// While the homeserver cannot show the message a 📌 is on, nothing is taken; the 📌 comes
/// again and counts once the server answers.
#[tokio::test]
async fn a_pin_on_a_message_the_server_cannot_show_yet_counts_once_it_can() {
    let bench = plenum_bot_on_tokio_clock().await;
    alice_said(&bench, "$idea", "Fahrradkeller aufräumen").await;
    let down = EventsDown::default();
    down.0.store(true, std::sync::atomic::Ordering::SeqCst);
    wiremock::Mock::given(down.clone())
        .respond_with(mxbot_common::testing::matrix_error(503, "M_UNKNOWN"))
        .with_priority(1)
        .mount(bench.server.server().server())
        .await;
    // what the pipeline fetches when the 📌 comes again
    bench
        .holds(
            HOUSE,
            json!({"type": "m.reaction", "event_id": "$pin", "sender": BEN,
                   "content": {"m.relates_to": {"rel_type": "m.annotation",
                                                "event_id": "$idea", "key": "📌"}}}),
        )
        .await;
    bench
        .deliver(HOUSE, vec![reaction("$pin", BEN, "$idea", "📌")])
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(bench.pending_tops("house").await, Vec::<String>::new());
    assert_eq!(bench.sends().await, Vec::<String>::new());

    down.0.store(false, std::sync::atomic::Ordering::SeqCst);
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(31)).await;
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    tokio::time::resume();
    let mut tops = Vec::new();
    for _ in 0..100 {
        tops = bench.pending_tops("house").await;
        if !tops.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(tops, ["Fahrradkeller aufräumen (alice)"]);
    for _ in 0..100 {
        if bench.server.sent().await.len() > 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        bench.sends().await,
        [format!("house reply to $idea: {NO_MEETING}")]
    );
}

/// A 📌 on a message in a thread is answered in that thread.
#[tokio::test]
async fn a_pin_in_a_thread_is_answered_in_the_thread() {
    let bench = plenum_bot().await;
    alice_said(&bench, "$root", "Hof").await;
    let in_thread = json!({"type": "m.room.message", "event_id": "$in-thread", "sender": ALICE,
        "content": {"msgtype": "m.text", "body": "Laub im Hof",
                    "m.relates_to": {"rel_type": "m.thread", "event_id": "$root",
                                     "is_falling_back": true,
                                     "m.in_reply_to": {"event_id": "$root"}}}});
    bench.holds(HOUSE, in_thread.clone()).await;
    bench.deliver(HOUSE, vec![raw(in_thread)]).await;
    bench.sends().await;
    bench
        .deliver(HOUSE, vec![reaction("$pin", BEN, "$in-thread", "📌")])
        .await;
    assert_eq!(bench.pending_tops("house").await, ["Laub im Hof (alice)"]);
    let sent = bench.server.sent().await;
    let relates = &sent.last().unwrap().content["m.relates_to"];
    assert_eq!(relates["rel_type"], "m.thread", "{relates}");
    assert_eq!(relates["event_id"], "$root", "{relates}");
    assert_eq!(
        relates["m.in_reply_to"]["event_id"], "$in-thread",
        "{relates}"
    );
}

/// The kitchen's room is encrypted: a 📌 there (reactions go in the clear) counts too.
#[tokio::test]
async fn a_pin_in_the_encrypted_kitchen_counts() {
    let bench = plenum_bot().await;
    said_in(&bench, KITCHEN, ALICE, "$dishes", "Spülmaschine").await;
    bench
        .deliver(KITCHEN, vec![reaction("$pin", BEN, "$dishes", "📌")])
        .await;
    assert_eq!(
        bench.pending_tops("kitchen").await,
        ["Spülmaschine (alice)"]
    );
    // the answer goes encrypted
    assert_eq!(bench.sends().await, ["kitchen m.room.encrypted"]);
}
