//! A plenum's room through Matrix (the mock homeserver): what the bot sends there by itself
//! is one message per meeting, that it starts, as formatted text with a plain body. The
//! messages of the version before (the link message, the chat template, the answers to
//! minutes, whose event IDs the state file still has) are left as they are: nothing is
//! edited, reacted to, pinned or deleted.

use std::collections::HashSet;

use mxbot_common::{
    matrix_sdk::ruma::RoomId,
    testing::{security, Homeserver},
    Bot,
};
use serde_json::json;

use super::{
    chat_flow::tests::{at, msg, occ, person, plenum, room, SAMPLE},
    fakes::FakeWiki,
    Engine,
};
use crate::{
    config::Plenum,
    state::{LinkMessage, State},
    MatrixChat,
};

const HOUSE: &str = "!house:example.org";

struct Matrix {
    server: Homeserver,
    engine: Engine<FakeWiki, MatrixChat>,
    _bot: Bot,
    _dir: tempfile::TempDir,
}

/// The engine of chat_flow's tests (chat minutes on, meetings on the 1st and the 15th of
/// November and December 2026) on Matrix: the mock homeserver, the bot in the house's room.
async fn on_matrix(plenums: Vec<Plenum>) -> Matrix {
    let server = Homeserver::new().await;
    let dir = tempfile::tempdir().unwrap();
    let bot = server
        .start_bot(&dir.path().join("bot"), &security(""))
        .await
        .unwrap();
    server.join(&bot, <&RoomId>::try_from(HOUSE).unwrap()).await;
    server.accept_sends().await;
    let mut engine = Engine::new(
        plenums,
        "Europe/Berlin".parse().unwrap(),
        FakeWiki::default(),
        MatrixChat::new(
            bot.client.clone(),
            bot.admin.admin_list().clone(),
            bot.privacy(),
        ),
        HashSet::from(["@admin:example.org".try_into().unwrap()]),
        State::default(),
        dir.path().join("state.json"),
    );
    engine.minutes.from_chat = true;
    {
        let mut st = engine.state.try_lock().unwrap();
        for p in &engine.plenums {
            let ps = st.plenums.entry(p.key.clone()).or_default();
            ps.occurrences = ["2026-11-01", "2026-11-15", "2026-12-01", "2026-12-15"]
                .iter()
                .map(|d| occ(&format!("{}#{d}", p.key), &format!("{d} 19:00")))
                .collect();
            ps.calendar_read = Some(at(2026, 10, 1, 0, 0));
        }
    }
    Matrix {
        server,
        engine,
        _bot: bot,
        _dir: dir,
    }
}

impl Matrix {
    /// Everything the bot asked the homeserver to change in a room, but its sends (which
    /// [`Homeserver::sent`] lists with the redactions): state events (pins), receipts, read
    /// markers and typing notices.
    async fn other_writes(&self) -> Vec<String> {
        let mut paths = Vec::new();
        for part in ["/state/", "/receipt/", "/read_markers", "/typing/"] {
            for request in self.server.requests_to(part).await {
                if request.method.as_str() != "GET" {
                    paths.push(request.url.path().to_owned());
                }
            }
        }
        paths
    }
}

/// A meeting with minutes from the chat, from its page to the days after its close, in a
/// room that still has the messages of the version before: the homeserver gets one event.
#[tokio::test]
async fn a_meeting_is_one_formatted_message_and_older_messages_are_left_alone() {
    let m = on_matrix(vec![plenum("house", "House plenum", HOUSE)]).await;
    let e = &m.engine;
    let id = "house#2026-11-15";
    e.tick(at(2026, 11, 12, 19, 0)).await; // the page
                                           // as the version before left it: a link message, a template message, the page announced
    {
        let mut st = e.state.lock().await;
        let meeting = (st.plenums.get_mut("house").unwrap().meetings)
            .get_mut(id)
            .unwrap();
        let before = |event: &str| LinkMessage {
            event: event.to_owned(),
            text: "as it was".to_owned(),
            edits: 0,
        };
        meeting.announce.done = true;
        meeting.link = Some(before("$link-before"));
        meeting.template.done = true;
        meeting.template_message = Some(before("$template-before"));
        e.save(&st).await.unwrap();
    }
    assert!(m.server.sent().await.is_empty(), "a page is no news");

    // it starts
    for (h, min) in [(18, 30), (18, 59), (19, 0), (19, 1), (19, 30)] {
        e.tick(at(2026, 11, 15, h, min)).await;
    }
    let sent = m.server.sent().await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    let start = &sent[0];
    assert_eq!(start.room.as_str(), HOUSE);
    assert_eq!(start.event_type, "m.room.message");
    assert_eq!(
        start.content,
        json!({
            "msgtype": "m.text",
            "body": "⏰ House plenum starts at 19:00. https://wiki.test/doc/house-plenum-2026-11-15",
            "format": "org.matrix.custom.html",
            "formatted_body": "⏰ <strong><a href=\"https://wiki.test/doc/house-plenum-2026-11-15\">House plenum</a></strong> starts at 19:00.",
            "m.mentions": {},
        })
    );

    // minutes in the chat, an edit of them, the close and the days after it
    let posted = at(2026, 11, 16, 10, 12);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, posted), posted)
        .await
        .unwrap();
    let fixed = SAMPLE.replace("Werkzeugregal", "Werkzeugregal und Leiter");
    let edited = at(2026, 11, 16, 10, 40);
    e.edited(
        &room(),
        "$m1",
        &person("Anna").id,
        "Anna",
        &fixed,
        edited,
        edited,
    )
    .await;
    for (d, h) in [(16, 12), (16, 13), (17, 9), (18, 9), (25, 9)] {
        e.tick(at(2026, 11, d, h, 0)).await;
        e.tick(at(2026, 11, d, h, 1)).await;
    }
    let st = e.state.lock().await;
    assert!(st.plenums["house"].meetings[id].close.done);
    drop(st);
    let page = e.wiki.by_title("House plenum 2026-11-15").unwrap().text;
    assert!(page.contains("Werkzeugregal und Leiter"), "{page}");

    let sent = m.server.sent().await;
    assert_eq!(
        sent.len(),
        1,
        "no message, edit, reaction or redaction besides the start: {sent:?}"
    );
    assert_eq!(m.other_writes().await, Vec::<String>::new());
}

/// The start's message again after a restart that lost its answer: the same transaction, so
/// the homeserver has one event.
#[tokio::test]
async fn a_start_sent_again_is_the_same_transaction() {
    let m = on_matrix(vec![plenum("house", "House plenum", HOUSE)]).await;
    let e = &m.engine;
    let id = "house#2026-11-15";
    e.tick(at(2026, 11, 12, 19, 0)).await;
    e.tick(at(2026, 11, 15, 19, 0)).await;
    {
        let mut st = e.state.lock().await;
        let meeting = (st.plenums.get_mut("house").unwrap().meetings)
            .get_mut(id)
            .unwrap();
        assert!(meeting.started.done);
        meeting.started.done = false;
    }
    e.tick(at(2026, 11, 15, 19, 1)).await;
    let sends = m.server.requests_to("/send/m.room.message/").await;
    assert_eq!(sends.len(), 2, "sent again");
    let transactions: HashSet<&str> = (sends.iter())
        .map(|r| r.url.path().rsplit('/').next().unwrap())
        .collect();
    assert_eq!(transactions.len(), 1, "{transactions:?}");
    assert!(
        e.state.lock().await.plenums["house"].meetings[id]
            .started
            .done
    );
}

/// A confidential meeting through Matrix: no link in either body.
#[tokio::test]
async fn a_confidential_meetings_message_has_no_link_in_either_body() {
    let mut finance = plenum("house", "Finance <group> & Co", HOUSE);
    finance.publication = crate::config::Publication::Confidential;
    let m = on_matrix(vec![finance]).await;
    let e = &m.engine;
    e.tick(at(2026, 11, 12, 19, 0)).await;
    e.tick(at(2026, 11, 15, 19, 0)).await;
    let sent = m.server.sent().await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(
        sent[0].content,
        json!({
            "msgtype": "m.text",
            "body": "⏰ Finance <group> & Co starts at 19:00.",
            "format": "org.matrix.custom.html",
            "formatted_body": "⏰ <strong>Finance &lt;group&gt; &amp; Co</strong> starts at 19:00.",
            "m.mentions": {},
        })
    );
}
