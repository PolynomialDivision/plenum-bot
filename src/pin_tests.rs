//! 📌 on a message in a plenum's room, against the mock homeserver (the bench of
//! `inbound_tests`): what `!top` as a reply does, and that a 📌 does nothing yet.

use serde_json::json;

use crate::inbound_tests::{plenum_bot, reaction, reply, text, Bench};

const HOUSE: &str = "!house:example.org";
const ALICE: &str = "@alice:example.org";
const BEN: &str = "@ben:example.org";

const NO_MEETING: &str = "house say 📝 Noted. House plenum has no meeting in the calendar yet; the topic goes onto the next page.";

/// Alice's message `id` with `body`, as the room had it and as the server answers for it.
async fn alice_said(bench: &Bench, id: &str, body: &str) {
    bench
        .holds(
            HOUSE,
            json!({"type": "m.room.message", "event_id": id, "sender": ALICE,
                   "content": {"msgtype": "m.text", "body": body}}),
        )
        .await;
    bench.deliver(HOUSE, vec![text(id, ALICE, body)]).await;
    bench.sends().await;
}

/// What `!top` as a reply does today: the message it answers is the topic, by its author;
/// without a meeting in the calendar it waits, and the bot says so. A second `!top` for the
/// same message is taken again.
#[tokio::test]
async fn today_top_as_a_reply_makes_the_message_a_topic_and_a_pin_does_nothing() {
    let bench = plenum_bot().await;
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
    assert_eq!(bench.sends().await, [NO_MEETING]);

    bench
        .deliver(HOUSE, vec![reply("$top-again", ALICE, "!top", "$idea")])
        .await;
    assert_eq!(
        bench.pending_tops("house").await,
        [
            "Fahrradkeller aufräumen (alice)",
            "Fahrradkeller aufräumen (alice)"
        ]
    );
    assert_eq!(bench.sends().await, [NO_MEETING]);
}
