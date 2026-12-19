//! A plenum's own settings (settings.rs).

use super::*;

#[tokio::test]
async fn room_settings_follow_the_organizers_and_the_house() {
    let mut p = plenum("house", "House plenum", "!house:x");
    p.organizers = HashSet::from(["@cara:x".try_into().unwrap()]);
    let t = setup(vec![p]);
    let e = &t.engine;
    let now = at(2026, 10, 20, 12, 0);
    let a = e
        .command(&room(), &anna(), cmd("!plenum set page_days 5"), now)
        .await;
    assert!(a.contains("Only the plenum's organizers"), "{a}");
    let cara = Sender {
        id: "@cara:x".try_into().unwrap(),
        name: "Cara".into(),
    };
    let a = e
        .command(&room(), &cara, cmd("!plenum set page_days 5"), now)
        .await;
    assert!(
        a.contains("Cara changed `page_days` of House plenum: 3 → **5**"),
        "{a}"
    );
    let a = e
        .command(&room(), &anna(), cmd("!plenum settings"), now)
        .await;
    assert!(a.contains("`page_days`: **5** (set in this room)"), "{a}");
    assert!(a.contains("Last change: Cara"), "{a}");
    let a = e
        .command(&room(), &cara, cmd("!plenum set page_days 5"), now)
        .await;
    assert!(a.contains("already"), "{a}");
    let a = e
        .command(&room(), &cara, cmd("!plenum set page_days 100"), now)
        .await;
    assert!(a.contains("1 to 60"), "{a}");
    let a = e
        .command(&room(), &cara, cmd("!plenum reset page_days"), now)
        .await;
    assert!(a.contains("(the default again)"), "{a}");
    // the settings are kept in a file of their own
    let saved = std::fs::read_to_string(t._dir.path().join("settings.json")).unwrap();
    assert!(saved.contains("\"by\": \"Cara\""), "{saved}");
    assert!(!std::fs::read_to_string(t._dir.path().join("state.json"))
        .unwrap()
        .contains("Cara"));

    // fixed by the house: the room cannot change them
    let mut fixed = plenum("house", "House plenum", "!house:x");
    fixed.room_settings = false;
    let t = setup(vec![fixed]);
    let a = t
        .engine
        .command(&room(), &anna(), cmd("!plenum set page_days 5"), now)
        .await;
    assert!(a.contains("set centrally"), "{a}");
}

/// What a room once chose for the bot's messages is no setting any more: its stored value
/// stays in the file (a version before reads it) and does nothing, and it cannot be set.
#[tokio::test]
async fn the_settings_of_messages_are_gone_and_their_stored_values_do_nothing() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    {
        let mut st = e.state.lock().await;
        let own = st.settings.plenums.entry("house".into()).or_default();
        own.values.insert("messages".into(), "all".into());
        own.values.insert("reminder".into(), "60".into());
        e.save(&st).await.unwrap();
    }
    let now = at(2026, 10, 20, 12, 0);
    let a = e
        .command(&room(), &anna(), cmd("!plenum settings"), now)
        .await;
    assert!(!a.contains("messages") && !a.contains("reminder"), "{a}");
    for text in ["!plenum set messages all", "!plenum set reminder 60"] {
        let a = e.command(&room(), &anna(), cmd(text), now).await;
        assert!(a.contains("There is no setting"), "{a}");
    }
    // no reminder an hour before, whatever the file says: only the start
    e.tick(at(2026, 10, 29, 19, 0)).await;
    e.tick(at(2026, 11, 1, 18, 0)).await;
    assert!(e.chat.texts().is_empty());
    e.tick(at(2026, 11, 1, 19, 0)).await;
    assert_eq!(e.chat.texts().len(), 1);
    let saved = std::fs::read_to_string(t._dir.path().join("settings.json")).unwrap();
    assert!(saved.contains("\"reminder\": \"60\""), "{saved}");
}
