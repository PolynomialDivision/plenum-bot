//! 📌 on a message (`Engine::pin`, meetings.rs): a topic as `!top` makes it.

use super::*;

/// The answer `!top <text>` from Anna gets from a fresh engine at `now` (after `ticks`).
async fn top_answer(text: &str, ticks: &[DateTime<Utc>], now: DateTime<Utc>) -> String {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    for at in ticks {
        t.engine.tick(*at).await;
    }
    t.engine
        .command(&room(), &anna(), cmd(&format!("!top {text}")), now)
        .await
}

#[tokio::test]
async fn a_pinned_message_is_one_topic_waiting_on_the_page_and_after_a_restart() {
    let mut t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let before = at(2026, 10, 20, 12, 0);
    // before the page: noted for the next meeting, as `!top` answers
    let a = t.engine.pin(&room(), "Anna", "Müll", before).await;
    assert_eq!(a, Some(top_answer("Müll", &[], before).await));
    assert!(a.unwrap().starts_with("📝 Noted for House plenum on "));
    // a second 📌 says nothing; `!top` for it is answered as always; neither adds it again
    assert_eq!(t.engine.pin(&room(), "Anna", "Müll", before).await, None);
    let a = t
        .engine
        .command(&room(), &anna(), cmd("!top Müll"), before)
        .await;
    assert!(a.starts_with("📝 Noted for House plenum on "), "{a}");
    assert_eq!(
        t.engine.state.lock().await.plenums["house"]
            .pending_tops
            .len(),
        1
    );
    // a restart remembers it
    restart(&mut t).await;
    assert_eq!(t.engine.pin(&room(), "Anna", "Müll", before).await, None);

    let opened = at(2026, 10, 29, 19, 0);
    t.engine.tick(opened).await;
    let doc = t.engine.wiki.by_title("House plenum 2026-11-01").unwrap();
    assert_eq!(doc.text.matches("### Müll").count(), 1, "{}", doc.text);

    // the page is open: on it at once, with its link, as `!top` answers
    let later = at(2026, 10, 30, 9, 0);
    assert_eq!(t.engine.pin(&room(), "Anna", "Müll", later).await, None);
    let a = t.engine.pin(&room(), "Ben", "Kaffee", later).await;
    assert_eq!(a, Some(top_answer("Kaffee", &[opened], later).await));
    assert_eq!(
        a.as_deref(),
        Some("✅ On the page: https://wiki.test/doc/house-plenum-2026-11-01")
    );
    assert_eq!(t.engine.pin(&room(), "Ben", "Kaffee", later).await, None);
    let doc = t.engine.wiki.by_title("House plenum 2026-11-01").unwrap();
    assert_eq!(doc.text.matches("### Kaffee").count(), 1, "{}", doc.text);
    assert!(
        doc.text.contains("**From:** Ben (from the chat)"),
        "{}",
        doc.text
    );
}

#[tokio::test]
async fn a_pin_in_a_room_of_two_plenums_is_answered_as_top_without_a_key() {
    let t = setup(vec![
        plenum(
            "kitchen-floor-0",
            "Kitchen plenum ground floor",
            "!kitchens:x",
        ),
        plenum("kitchen-floor-3", "Kitchen plenum 3rd floor", "!kitchens:x"),
    ]);
    let r: OwnedRoomId = "!kitchens:x".try_into().unwrap();
    let now = at(2026, 10, 20, 12, 0);
    let top = t
        .engine
        .command(&r, &anna(), cmd("!top Spülmaschine"), now)
        .await;
    assert!(top.contains("several plenums"), "{top}");
    assert_eq!(
        t.engine.pin(&r, "Anna", "Spülmaschine", now).await,
        Some(top)
    );
}
