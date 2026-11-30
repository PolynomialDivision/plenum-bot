//! Where the bot writes to a person (`message_person`) and where a link code goes
//! (`link_delivery`), against the mock homeserver: a direct chat from before an update is written
//! into, and no other chat is opened.

use chrono::Utc;
use mxbot_common::{
    directory::{Choice, LinkRequest, People, Person},
    testing::wiremock,
};
use serde_json::json;
use tokio::sync::Mutex;

use crate::{
    engine::Chat as _,
    inbound_tests::{plenum_bot, plenum_bot_on_tokio_clock, room, text, user, Bench},
    link_delivery::{self, Desk},
    state::{LinkOutcome, State},
};

/// A person's direct chat with the bot: in the bot's `m.direct`, the two of them joined.
const PAULA_DM: &str = "!paula-dm:elsewhere.org";
/// An account on another server (the house's is `example.org`).
const PAULA: &str = "@paula:elsewhere.org";
/// The chat a `createRoom` makes.
const SECOND: &str = "!second:example.org";

/// The bot's direct chat with Paula, as the sync brought it (the server's `/state` is the
/// test's), and a server that makes `SECOND` when the bot creates a room.
async fn with_paulas_chat(bench: &Bench) {
    bench
        .server
        .admin_dm(&bench.bot, room(PAULA_DM), user(PAULA))
        .await;
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::path_regex(r"/createRoom$"))
        .respond_with(
            wiremock::ResponseTemplate::new(200).set_body_json(json!({"room_id": SECOND})),
        )
        .mount(bench.server.server().server())
        .await;
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::path_regex(r"/invite$"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(bench.server.server().server())
        .await;
}

async fn asked(bench: &Bench, verb: &str, part: &str) -> usize {
    bench
        .server
        .requests_to(part)
        .await
        .iter()
        .filter(|r| r.method.as_str() == verb)
        .count()
}

/// The first lines of what the bot sent into `room_id`.
async fn said_in(bench: &Bench, room_id: &str) -> Vec<String> {
    bench
        .server
        .sent()
        .await
        .iter()
        .filter(|s| s.room == room_id && s.event_type == "m.room.message")
        .map(|s| s.first_line().to_owned())
        .collect()
}

fn desk() -> Desk {
    Desk {
        key: b"test-key".to_vec(),
        house_server: "example.org".into(),
        choose_url: None,
    }
}

/// Paula's link request, made when a test first asks for it (the same one each time: its key
/// has the time).
fn paulas_request() -> LinkRequest {
    static AT: std::sync::OnceLock<chrono::DateTime<Utc>> = std::sync::OnceLock::new();
    LinkRequest {
        person: "u-paula".into(),
        username: "paula".into(),
        account: user(PAULA).to_owned(),
        at: *AT.get_or_init(Utc::now),
        linked: Vec::new(),
    }
}

fn people() -> People {
    let house = user("@paula:example.org").to_owned();
    People::new(vec![Person {
        id: "u-paula".into(),
        username: "paula".into(),
        name: String::new(),
        active: true,
        accounts: vec![house.clone()],
        groups: Default::default(),
        house: Some(house),
        links: Vec::new(),
        choice: Choice::None,
        stay_until: None,
    }])
}

/// One round of the link requests with Paula's.
async fn link_round(bench: &Bench, state: &Mutex<State>, dir: &tempfile::TempDir) {
    let request = paulas_request();
    link_delivery::round(
        &bench.engine.chat,
        &desk(),
        state,
        &dir.path().join("link-state.json"),
        Some(std::slice::from_ref(&request)),
        Some(&people()),
        Utc::now(),
    )
    .await;
}

/// A message to a person whose direct chat is private: it goes there; no chat is opened, nobody
/// invited, nothing left.
#[tokio::test]
async fn a_message_to_a_person_goes_into_their_private_chat_and_opens_none() {
    let bench = plenum_bot().await;
    with_paulas_chat(&bench).await;
    let _state = bench
        .server
        .private_state(room(PAULA_DM), user(PAULA))
        .await;
    bench
        .engine
        .chat
        .message_person(user(PAULA), "👋 Hallo", "test-hello")
        .await
        .unwrap();
    assert_eq!(said_in(&bench, PAULA_DM).await, ["👋 Hallo"]);
    assert_eq!(asked(&bench, "POST", "/createRoom").await, 0);
    assert_eq!(asked(&bench, "POST", "/invite").await, 0);
    assert_eq!(asked(&bench, "POST", "/leave").await, 0);
}

/// A link request for an account whose direct chat with the bot is private: who asked and the
/// code go there, in one round; no chat is opened.
#[tokio::test]
async fn a_link_code_goes_into_the_accounts_private_chat_and_opens_none() {
    let bench = plenum_bot().await;
    with_paulas_chat(&bench).await;
    let _state = bench
        .server
        .private_state(room(PAULA_DM), user(PAULA))
        .await;
    let dir = tempfile::tempdir().unwrap();
    let state = Mutex::new(State::default());
    link_round(&bench, &state, &dir).await;
    let st = state.lock().await;
    let delivery = &st.link_requests[&paulas_request().key()];
    assert_eq!(delivery.room.as_deref(), Some(PAULA_DM));
    assert_eq!(delivery.outcome, LinkOutcome::Sent);
    assert_eq!(
        said_in(&bench, PAULA_DM).await.len(),
        2,
        "who asked, the code"
    );
    assert_eq!(asked(&bench, "POST", "/createRoom").await, 0);
    assert_eq!(asked(&bench, "POST", "/invite").await, 0);
    assert_eq!(asked(&bench, "POST", "/leave").await, 0);
}

/// A link request while the server cannot say whether the account's direct chat is private: no
/// second chat (before: a new one), the delivery waits without counting a failure, and the
/// next round, once the server can say, takes the chat.
#[tokio::test]
async fn a_link_request_while_the_server_cannot_say_opens_no_second_chat() {
    let bench = plenum_bot().await;
    with_paulas_chat(&bench).await;
    let down = bench
        .server
        .private_state(room(PAULA_DM), user(PAULA))
        .await;
    down.set(true);
    let dir = tempfile::tempdir().unwrap();
    let state = Mutex::new(State::default());
    link_round(&bench, &state, &dir).await;
    assert_eq!(
        asked(&bench, "POST", "/createRoom").await,
        0,
        "no second chat"
    );
    {
        let st = state.lock().await;
        let delivery = &st.link_requests[&paulas_request().key()];
        assert_eq!(delivery.room, None);
        assert_eq!(delivery.outcome, LinkOutcome::Pending);
        assert_eq!(delivery.attempts, 0);
    }
    assert!(said_in(&bench, PAULA_DM).await.is_empty());

    down.set(false);
    link_round(&bench, &state, &dir).await;
    let st = state.lock().await;
    let delivery = &st.link_requests[&paulas_request().key()];
    assert_eq!(delivery.room.as_deref(), Some(PAULA_DM));
    assert_eq!(delivery.outcome, LinkOutcome::Sent);
    assert_eq!(asked(&bench, "POST", "/createRoom").await, 0);
}

/// A message to a person while the server cannot say whether their direct chat is private:
/// nothing sent and no chat opened (before: sent there without asking); the engine tries again
/// next round.
#[tokio::test]
async fn a_message_to_a_person_while_the_server_cannot_say_waits() {
    let bench = plenum_bot().await;
    with_paulas_chat(&bench).await;
    let down = bench
        .server
        .private_state(room(PAULA_DM), user(PAULA))
        .await;
    down.set(true);
    let result = bench
        .engine
        .chat
        .message_person(user(PAULA), "👋 Hallo", "test-hello")
        .await;
    assert!(result.is_err());
    assert!(result.unwrap_err().is::<crate::engine::AskAgain>());
    assert!(said_in(&bench, PAULA_DM).await.is_empty());
    assert_eq!(asked(&bench, "POST", "/createRoom").await, 0);
}

/// A message to a person whose direct chat is not encrypted (the server says so): a new,
/// encrypted chat with them, and the message there (before: into the unencrypted one).
#[tokio::test]
async fn a_message_to_a_person_whose_direct_chat_is_unencrypted_goes_into_a_new_one() {
    let bench = plenum_bot().await;
    // the server's `/state`: the two of them, no encryption (as `admin_dm` answers it)
    with_paulas_chat(&bench).await;
    bench
        .engine
        .chat
        .message_person(user(PAULA), "👋 Hallo", "test-hello")
        .await
        .unwrap();
    assert!(said_in(&bench, PAULA_DM).await.is_empty());
    assert_eq!(asked(&bench, "POST", "/createRoom").await, 1);
    assert_eq!(said_in(&bench, SECOND).await, ["👋 Hallo"]);
}

/// The server's `/state` of `chat` from now on: the bot joined, `who` invited, encrypted (a chat
/// the bot opened that waits for them).
async fn waiting_for(bench: &Bench, chat: &str, who: &str) {
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path(format!(
            "/_matrix/client/v3/rooms/{chat}/state"
        )))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(json!([
            {"type": "m.room.member", "state_key": mxbot_common::testing::BOT_USER,
             "sender": mxbot_common::testing::BOT_USER, "content": {"membership": "join"},
             "event_id": "$m-bot", "origin_server_ts": 0},
            {"type": "m.room.member", "state_key": who,
             "sender": mxbot_common::testing::BOT_USER, "content": {"membership": "invite"},
             "event_id": "$m-who", "origin_server_ts": 0},
            {"type": "m.room.encryption", "state_key": "", "sender": mxbot_common::testing::BOT_USER,
             "content": {"algorithm": "m.megolm.v1.aes-sha2"}, "event_id": "$enc",
             "origin_server_ts": 0},
        ])))
        .with_priority(1)
        .mount(bench.server.server().server())
        .await;
}

/// Two messages to a person who has not joined the chat the first one opened: both go into that
/// chat, no second `createRoom` (as before the register).
#[tokio::test]
async fn two_messages_to_a_person_who_has_not_joined_yet_go_into_one_chat() {
    let bench = plenum_bot().await;
    with_paulas_chat(&bench).await;
    // her old chat is not encrypted: the first message opens a new one
    bench
        .engine
        .chat
        .message_person(user(PAULA), "👋 Hallo", "test-hello")
        .await
        .unwrap();
    assert_eq!(asked(&bench, "POST", "/createRoom").await, 1);
    // the sync brings the new chat as her direct chat; she is invited, not joined
    bench
        .server
        .direct(&bench.bot, room(SECOND), user(PAULA))
        .await;
    waiting_for(&bench, SECOND, PAULA).await;
    bench
        .engine
        .chat
        .message_person(user(PAULA), "👋 Noch einmal", "test-again")
        .await
        .unwrap();
    assert_eq!(
        asked(&bench, "POST", "/createRoom").await,
        1,
        "no second chat"
    );
    assert_eq!(
        said_in(&bench, SECOND).await,
        ["👋 Hallo", "👋 Noch einmal"]
    );
}

const LINK_ELSEWHERE: &str =
    "🔒 `!link` bitte nur in einem Direktchat mit mir: der Code ist nur für dich.";

/// `!link` in a chat of two that is not private (not encrypted): where it works, no code
/// (before: the code, the room had two members).
#[tokio::test]
async fn no_link_code_in_a_chat_of_two_that_is_not_private() {
    let bench = plenum_bot().await;
    with_paulas_chat(&bench).await;
    bench
        .deliver(PAULA_DM, vec![text("$link-open", PAULA, "!link paula")])
        .await;
    assert_eq!(said_in(&bench, PAULA_DM).await, [LINK_ELSEWHERE]);
}

/// `!link` in her private chat while the server cannot say whether it is private: no code now
/// (before: the code without asking), the code once it can say.
#[tokio::test]
async fn a_link_code_while_the_server_cannot_say_comes_later() {
    let bench = plenum_bot_on_tokio_clock().await;
    with_paulas_chat(&bench).await;
    let down = bench
        .server
        .private_state(room(PAULA_DM), user(PAULA))
        .await;
    down.set(true);
    bench
        .holds(
            PAULA_DM,
            json!({"type": "m.room.message", "event_id": "$link-unsure", "sender": PAULA,
                   "content": {"msgtype": "m.text", "body": "!link paula"}}),
        )
        .await;
    bench
        .deliver(PAULA_DM, vec![text("$link-unsure", PAULA, "!link paula")])
        .await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(said_in(&bench, PAULA_DM).await.is_empty(), "no code yet");
    down.set(false);
    tokio::time::pause();
    tokio::time::advance(std::time::Duration::from_secs(31)).await;
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    tokio::time::resume();
    let mut said = Vec::new();
    for _ in 0..100 {
        said = said_in(&bench, PAULA_DM).await;
        if !said.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].starts_with("🔗 Code für das Hauskonto"), "{said:?}");
}
