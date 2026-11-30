//! The bot's messages from before an update, through Matrix: the link message, the chat
//! minutes template and the answer to a minutes message, their event IDs in the state file as
//! the running image writes it. After the update the bot edits those messages (with the
//! engine's transaction IDs) and posts none of them anew.

use std::collections::HashSet;

use mxbot_common::{
    matrix_sdk::ruma::RoomId,
    testing::{security, Homeserver, Sent},
    Bot,
};
use serde_json::{json, Value};

use super::{
    chat_flow::tests::{at, msg, occ, person, plenum, room, SAMPLE},
    fakes::FakeWiki,
    Engine,
};
use crate::{
    config::{Messages, PdfConfig, Plenum},
    state::State,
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
        PdfConfig {
            enabled: false,
            font_dir: String::new(),
            post_to_room: false,
        },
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
    /// The state files (`state.json`, `minutes.json`) say `event` where they said `posted` (as
    /// if the image before the update had posted it), and the engine goes on from them.
    async fn posted_before(&self, posted: &str, event: &str) {
        let path = self._dir.path().join("state.json");
        let (from, to) = (format!("\"{posted}\""), format!("\"{event}\""));
        let mut found = false;
        for file in [path.clone(), crate::state::minutes_path(&path)] {
            let text = std::fs::read_to_string(&file).unwrap();
            found |= text.contains(&from);
            std::fs::write(&file, text.replace(&from, &to)).unwrap();
        }
        assert!(found, "{posted} in the state files");
        *self.engine.state.lock().await = State::load(&path).await.unwrap();
    }

    /// The bot's messages from the `n`th of its sends on.
    async fn sent_from(&self, n: usize) -> Vec<Sent> {
        self.server.sent().await.split_off(n)
    }

    /// The transaction IDs of the bot's edits, in order, each once.
    async fn edit_transactions(&self) -> Vec<String> {
        let mut txns: Vec<String> = (self.server.requests_to("/send/m.room.message/").await)
            .iter()
            .filter(|r| String::from_utf8_lossy(&r.body).contains("m.replace"))
            .map(|r| r.url.path().rsplit('/').next().unwrap().replace("%24", "$"))
            .collect();
        txns.dedup();
        txns
    }
}

fn relates(sent: &Sent) -> Value {
    sent.content["m.relates_to"].clone()
}

#[tokio::test]
async fn a_link_message_from_before_the_update_is_edited_when_its_meeting_moves() {
    let mut quiet = plenum("house", "House plenum", HOUSE);
    quiet.messages = Messages::Quiet;
    let m = on_matrix(vec![quiet]).await;
    let e = &m.engine;
    // the page of 1 November and its link message
    e.tick(at(2026, 10, 29, 19, 0)).await;
    let id = "house#2026-11-01";
    let link = (e.state.lock().await.plenums["house"].meetings[id]
        .link
        .clone())
    .expect("a link message")
    .event;
    m.posted_before(&link, "$link-before").await;
    let before = m.server.sent().await.len();

    // moved to the 2nd
    let mut list = e.state.lock().await.plenums["house"].occurrences.clone();
    for o in list.iter_mut().filter(|o| o.id == id) {
        *o = occ(id, "2026-11-02 19:00");
    }
    e.apply_calendar("house", list, at(2026, 10, 30, 9, 0))
        .await;
    e.tick(at(2026, 10, 30, 9, 0)).await;
    e.tick(at(2026, 10, 30, 9, 1)).await;

    let sent = m.sent_from(before).await;
    assert_eq!(sent.len(), 1, "one edit, nothing posted: {sent:?}");
    assert_eq!(
        relates(&sent[0]),
        json!({"rel_type": "m.replace", "event_id": "$link-before"})
    );
    let shown = sent[0].content["m.new_content"]["body"].as_str().unwrap();
    assert!(
        shown.contains("Monday, 2 November") && shown.contains("moved from"),
        "{shown}"
    );
    assert_eq!(sent[0].content["m.mentions"], json!({}));
    assert_eq!(m.edit_transactions().await, ["plenum-edit-$link-before-1"]);
    let st = e.state.lock().await;
    let link = st.plenums["house"].meetings[id].link.as_ref().unwrap();
    assert_eq!((link.event.as_str(), link.edits), ("$link-before", 1));
}

#[tokio::test]
async fn an_answer_to_minutes_from_before_the_update_is_edited_when_they_change() {
    let m = on_matrix(vec![plenum("house", "House plenum", HOUSE)]).await;
    let e = &m.engine;
    e.tick(at(2026, 11, 12, 19, 0)).await;
    let posted = at(2026, 11, 16, 10, 12);
    e.message(&room(), msg("$m1", "Anna", SAMPLE, posted), posted)
        .await;
    let answer = {
        let st = e.state.lock().await;
        let f = st.minutes.plenums["house"].filings.values().next().unwrap();
        f.messages[0]
            .receipt_message
            .clone()
            .expect("an answer")
            .event
    };
    m.posted_before(&answer, "$answer-before").await;
    let before = m.server.sent().await.len();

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

    let sent = m.sent_from(before).await;
    assert_eq!(sent.len(), 1, "one edit, nothing posted: {sent:?}");
    assert_eq!(
        relates(&sent[0]),
        json!({"rel_type": "m.replace", "event_id": "$answer-before"})
    );
    assert!(sent[0].content["m.new_content"]["body"]
        .as_str()
        .unwrap()
        .contains("Postponed (1): Werkzeugregal und Leiter"));
    assert_eq!(
        m.edit_transactions().await,
        ["plenum-edit-$answer-before-1"]
    );
}

#[tokio::test]
async fn a_template_from_before_the_update_is_shortened_when_its_meeting_closes() {
    let mut m = on_matrix(vec![plenum("house", "House plenum", HOUSE)]).await;
    // the meeting closes without waiting for minutes
    m.engine.minutes.wait_days = 0;
    let e = &m.engine;
    let id = "house#2026-11-15";
    // the page, the reminder and the template after it
    for (d, h, min) in [(12, 19, 0), (15, 18, 30), (15, 18, 31)] {
        e.tick(at(2026, 11, d, h, min)).await;
    }
    let template = (e.state.lock().await.plenums["house"].meetings[id].template_message)
        .clone()
        .expect("a template message")
        .event;
    m.posted_before(&template, "$template-before").await;
    let before = m.server.sent().await.len();

    // closed without minutes
    for (d, h, min) in [(16, 9, 0), (16, 9, 1)] {
        e.tick(at(2026, 11, d, h, min)).await;
    }

    let edits: Vec<Sent> = (m.sent_from(before).await.into_iter())
        .filter(|s| s.rel_type() == Some("m.replace"))
        .collect();
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(
        relates(&edits[0]),
        json!({"rel_type": "m.replace", "event_id": "$template-before"})
    );
    assert!(edits[0].content["m.new_content"]["body"]
        .as_str()
        .unwrap()
        .starts_with("📋 Template for House plenum"));
    assert_eq!(
        m.edit_transactions().await,
        ["plenum-edit-$template-before-1"]
    );
    // nothing posted anew that the state file had
    assert!(m
        .sent_from(before)
        .await
        .iter()
        .all(|s| !s.body().starts_with("📋 Template for")));
}
