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
        .command(&room(), &anna(), cmd("!plenum set messages quiet"), now)
        .await;
    assert!(a.contains("Only the plenum's organizers"), "{a}");
    let cara = Sender {
        id: "@cara:x".try_into().unwrap(),
        name: "Cara".into(),
    };
    let a = e
        .command(&room(), &cara, cmd("!plenum set messages quiet"), now)
        .await;
    assert!(
        a.contains("Cara changed `messages` of House plenum: all → **quiet**"),
        "{a}"
    );
    let a = e
        .command(&room(), &anna(), cmd("!plenum settings"), now)
        .await;
    assert!(
        a.contains("`messages`: **quiet** (set in this room)"),
        "{a}"
    );
    assert!(a.contains("Last change: Cara"), "{a}");
    let a = e
        .command(&room(), &cara, cmd("!plenum set messages quiet"), now)
        .await;
    assert!(a.contains("already"), "{a}");
    let a = e
        .command(&room(), &cara, cmd("!plenum set page_days 100"), now)
        .await;
    assert!(a.contains("1 to 60"), "{a}");
    let a = e
        .command(&room(), &cara, cmd("!plenum reset messages"), now)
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
        .command(&room(), &anna(), cmd("!plenum set reminder 60"), now)
        .await;
    assert!(a.contains("set centrally"), "{a}");
}

#[tokio::test]
async fn a_setting_from_an_admin_is_said_in_a_room_that_hears_everything() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    let dm: OwnedRoomId = "!dm:x".try_into().unwrap();
    let a = e
        .command_in(
            &dm,
            &admin(),
            crate::commands::parse_for("!plenum set house reminder 60", &["house"]).unwrap(),
            at(2026, 10, 20, 12, 0),
            Scope::AdminDm,
        )
        .await;
    assert!(a.contains("30 → **60**"), "{a}");
    assert_eq!(e.chat.kinds(), [Notice::Setting]);
    // and the reminder comes an hour before
    e.tick(at(2026, 10, 29, 19, 0)).await;
    e.tick(at(2026, 11, 1, 18, 0)).await;
    assert_eq!(
        e.chat.kinds(),
        [Notice::Setting, Notice::Link, Notice::Reminder]
    );
}
