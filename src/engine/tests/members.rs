//! The rooms' members (members.rs).

use super::*;
use crate::engine::members::room_rule;

#[tokio::test]
async fn a_groups_room_follows_the_group() {
    let t = setup(vec![kitchen()]);
    let mut e = t.engine;
    e.me = Some("@plenum-bot:x".try_into().unwrap());
    e.keep = HashSet::from(["@calendar-bot:x".try_into().unwrap()]);
    let m = |id: &str, admin: bool| {
        (
            "!k1:x".to_owned(),
            Member {
                id: id.try_into().unwrap(),
                admin,
                joined: true,
            },
        )
    };
    e.chat.members.lock().unwrap().extend([
        m("@plenum-bot:x", true),
        m("@calendar-bot:x", false),
        m("@sam:x", true),
        m("@anna:x", false),
        m("@eve:x", false),
    ]);
    e.chat.unknown.lock().unwrap().push("@ghost:x".into());
    let people = || {
        vec![
            resident("anna", &["kitchen-floor-1"]),
            resident("ben", &["kitchen-floor-1"]),
            resident("ghost", &["kitchen-floor-1"]),
        ]
    };
    sync(
        &e,
        house_read(people(), at(2026, 10, 22, 10, 0)),
        at(2026, 10, 22, 10, 0),
    )
    .await;
    let here: Vec<String> = e
        .chat
        .members
        .lock()
        .unwrap()
        .iter()
        .map(|(_, m)| m.id.to_string())
        .collect();
    assert!(here.contains(&"@ben:x".to_owned()));
    assert!(!here.contains(&"@eve:x".to_owned()));
    for kept in ["@plenum-bot:x", "@calendar-bot:x", "@sam:x", "@anna:x"] {
        assert!(here.contains(&kept.to_owned()), "{kept}");
    }
    let removed = e.chat.removed.lock().unwrap().clone();
    assert_eq!(removed.len(), 1);
    assert!(removed[0].2.contains("kitchen-floor-1"));
    // ben leaves on his own: not invited again; the ghost is tried again a day later
    e.chat
        .members
        .lock()
        .unwrap()
        .retain(|(_, m)| m.id != "@ben:x");
    let now = at(2026, 10, 22, 10, 15);
    sync(&e, house_read(people(), now), now).await;
    assert!(!members_of(&e, "!k1:x").contains("@ben:x"));
    e.chat.unknown.lock().unwrap().clear();
    let now = at(2026, 10, 22, 12, 0);
    sync(&e, house_read(people(), now), now).await;
    assert!(!members_of(&e, "!k1:x").contains("@ghost:x"));
    let now = at(2026, 10, 23, 11, 0);
    sync(&e, house_read(people(), now), now).await;
    assert!(members_of(&e, "!k1:x").contains("@ghost:x"));
    // a group the directory does not know (the config names a wrong one): the room is left
    // alone, and the round counts as failed until it does
    let before = e.chat.members.lock().unwrap().len();
    let now = at(2026, 10, 23, 12, 0);
    let wrong = read(vec![resident("x", &["residents"])], &["residents"], now);
    let round = e.sync_members_after(Ok(wrong), now).await;
    assert_eq!(round, Err("members: 1 room failed".to_owned()));
    assert_eq!(e.chat.members.lock().unwrap().len(), before);
    let now = at(2026, 10, 23, 12, 15);
    sync(&e, house_read(people(), now), now).await;
}

#[tokio::test]
async fn an_emptied_group_empties_its_room_but_for_the_admins_and_the_bots() {
    let t = setup(vec![kitchen(), finance()]);
    let mut e = t.engine;
    e.me = Some("@plenum-bot:x".try_into().unwrap());
    e.keep = HashSet::from([
        "@calendar-bot:x".try_into().unwrap(),
        "@admin:example.org".try_into().unwrap(),
    ]);
    e.chat.members.lock().unwrap().extend([
        in_room("!k1:x", "@plenum-bot:x", true),
        in_room("!k1:x", "@calendar-bot:x", false),
        in_room("!k1:x", "@sam:x", true),
        in_room("!k1:x", "@admin:example.org", false),
        in_room("!k1:x", "@anna:x", false),
        in_room("!k1:x", "@eve:x", false),
        in_room("!fin:x", "@plenum-bot:x", true),
        in_room("!fin:x", "@ben:x", false),
    ]);
    // the last members left the kitchen's group: it exists, with nobody in it
    let now = at(2026, 10, 22, 10, 0);
    sync(
        &e,
        house_read(vec![resident("ben", &["finance"])], now),
        now,
    )
    .await;
    assert_eq!(
        members_of(&e, "!k1:x"),
        set_of(&[
            "@plenum-bot:x",
            "@calendar-bot:x",
            "@sam:x",
            "@admin:example.org"
        ])
    );
    // only that room's members: the finance room is as it was
    assert_eq!(
        members_of(&e, "!fin:x"),
        set_of(&["@plenum-bot:x", "@ben:x"])
    );
    let removed = e.chat.removed.lock().unwrap().clone();
    assert_eq!(removed.len(), 2, "{removed:?}");
    assert!(removed.iter().all(|(r, _, _)| r == "!k1:x"));
    assert!(e.state.lock().await.rooms["!k1:x"].invited.is_empty());
    // someone joins the group again: invited again
    let now = at(2026, 10, 22, 10, 15);
    let people = vec![
        resident("anna", &["kitchen-floor-1"]),
        resident("ben", &["finance"]),
    ];
    sync(&e, house_read(people, now), now).await;
    assert!(members_of(&e, "!k1:x").contains("@anna:x"));
}

#[tokio::test]
async fn an_empty_house_group_changes_no_room() {
    let mut house = plenum("house", "House plenum", "!house:x");
    house.group = Some("residents".into());
    let e = managing(vec![kitchen(), house]);
    e.chat.members.lock().unwrap().extend([
        in_room("!house:x", "@plenum-bot:x", true),
        in_room("!house:x", "@anna:x", false),
        in_room("!k1:x", "@plenum-bot:x", true),
        in_room("!k1:x", "@anna:x", false),
    ]);
    let before = e.chat.members.lock().unwrap().clone();
    // a broken directory: residents exists with nobody in it
    let now = at(2026, 10, 22, 10, 0);
    let why = e
        .sync_members_after(
            Ok(house_read(
                vec![resident("cara", &["kitchen-floor-1"])],
                now,
            )),
            now,
        )
        .await
        .unwrap_err();
    assert!(why.contains("residents"), "{why}");
    assert_eq!(*e.chat.members.lock().unwrap(), before);
    assert!(e.chat.removed.lock().unwrap().is_empty());
    assert!(e.state.lock().await.rooms.is_empty());
}

#[tokio::test]
async fn a_failed_or_stale_directory_read_changes_nothing() {
    let e = managing(vec![kitchen(), plenum("house", "House plenum", "!house:x")]);
    e.chat.members.lock().unwrap().extend([
        in_room("!k1:x", "@plenum-bot:x", true),
        in_room("!k1:x", "@anna:x", false),
        in_room("!k1:x", "@eve:x", false),
    ]);
    let before = e.chat.members.lock().unwrap().clone();
    let now = at(2026, 10, 22, 10, 0);
    let why = e
        .sync_members_after(Err(anyhow::anyhow!("reading the directory: 403")), now)
        .await
        .unwrap_err();
    assert!(why.contains("403"), "{why}");
    // a read older than stale_after (60 min): nothing either
    let people = || {
        vec![
            resident("anna", &["kitchen-floor-1"]),
            resident("ben", &["kitchen-floor-1"]),
        ]
    };
    let old = house_read(people(), now - Duration::minutes(61));
    assert!(e
        .sync_members(&old, now)
        .await
        .unwrap_err()
        .contains("61 min"));
    assert_eq!(*e.chat.members.lock().unwrap(), before);
    assert!(e.chat.removed.lock().unwrap().is_empty());
    assert!(e.state.lock().await.rooms.is_empty());
    // a read that worked: the same path changes the room
    let now = at(2026, 10, 22, 10, 15);
    sync(&e, house_read(people(), now), now).await;
    assert_eq!(
        members_of(&e, "!k1:x"),
        set_of(&["@plenum-bot:x", "@anna:x", "@ben:x"])
    );
}

/// A removal or a room that fails: the round goes on with the others and ends as failed, so
/// the bot's status shows it; the round after the cause is gone is good again.
#[tokio::test]
async fn a_round_with_a_failed_removal_or_room_does_the_rest_and_ends_as_failed() {
    let e = managing(vec![kitchen(), finance()]);
    e.chat.members.lock().unwrap().extend([
        in_room("!k1:x", "@plenum-bot:x", true),
        in_room("!k1:x", "@anna:x", false),
        in_room("!k1:x", "@cara:x", false),
        in_room("!k1:x", "@eve:x", false),
        in_room("!fin:x", "@plenum-bot:x", true),
        in_room("!fin:x", "@olaf:x", false),
    ]);
    let people = || {
        vec![
            resident("anna", &["kitchen-floor-1"]),
            resident("ben", &["finance"]),
        ]
    };
    // cara cannot be removed, the finance room cannot be read: eve goes all the same
    *e.chat.unremovable.lock().unwrap() = vec!["@cara:x".into()];
    *e.chat.unreadable.lock().unwrap() = vec!["!fin:x".into()];
    let now = at(2026, 10, 22, 10, 0);
    let round = e
        .sync_members_after(Ok(house_read(people(), now)), now)
        .await;
    assert_eq!(
        round,
        Err("members: 1 room and 1 removal failed".to_owned())
    );
    assert_eq!(
        members_of(&e, "!k1:x"),
        set_of(&["@plenum-bot:x", "@anna:x", "@cara:x"])
    );
    // the finance room answers again: only the removal is left
    e.chat.unreadable.lock().unwrap().clear();
    let now = at(2026, 10, 22, 10, 15);
    let round = e
        .sync_members_after(Ok(house_read(people(), now)), now)
        .await;
    assert_eq!(round, Err("members: 1 removal failed".to_owned()));
    assert_eq!(
        members_of(&e, "!fin:x"),
        set_of(&["@plenum-bot:x", "@ben:x"])
    );
    // tried again by itself: a good round
    e.chat.unremovable.lock().unwrap().clear();
    let now = at(2026, 10, 22, 10, 30);
    sync(&e, house_read(people(), now), now).await;
    assert_eq!(
        members_of(&e, "!k1:x"),
        set_of(&["@plenum-bot:x", "@anna:x"])
    );
}

#[tokio::test]
async fn a_teams_group_counts_only_for_residents() {
    let mut house = plenum("house", "House plenum", "!house:x");
    house.group = Some("residents".into());
    let mut k = kitchen();
    k.require_group = Some("residents".into());
    let e = managing(vec![house, k]);
    e.chat.members.lock().unwrap().extend([
        in_room("!k1:x", "@plenum-bot:x", true),
        in_room("!k1:x", "@sam:x", true),
        in_room("!k1:x", "@anna:x", false),
        in_room("!k1:x", "@olaf:x", false), // moved out, still in the kitchen's group
        in_room("!house:x", "@plenum-bot:x", true),
        in_room("!house:x", "@anna:x", false),
        in_room("!house:x", "@olaf:x", false),
    ]);
    let people = vec![
        resident("anna", &["residents", "kitchen-floor-1"]),
        resident("cara", &["residents", "kitchen-floor-1"]),
        resident("olaf", &["former-residents", "kitchen-floor-1"]),
        resident("ben", &["kitchen-floor-1"]),
    ];
    // without the house group in the read, the kitchen and the house are left alone, and the
    // round counts as failed
    let now = at(2026, 10, 22, 9, 0);
    let partial = read(
        vec![resident("anna", &["kitchen-floor-1"])],
        &["kitchen-floor-1"],
        now,
    );
    let round = e.sync_members_after(Ok(partial), now).await;
    assert_eq!(round, Err("members: 2 rooms failed".to_owned()));
    assert!(e.chat.removed.lock().unwrap().is_empty());
    let now = at(2026, 10, 22, 10, 0);
    sync(&e, house_read(people, now), now).await;
    // olaf (person E) is removed, ben (not living here) is not invited, cara (lives here) is
    assert_eq!(
        members_of(&e, "!k1:x"),
        set_of(&["@plenum-bot:x", "@sam:x", "@anna:x", "@cara:x"])
    );
    assert_eq!(
        members_of(&e, "!house:x"),
        set_of(&["@plenum-bot:x", "@anna:x", "@cara:x"])
    );
    let removed = e.chat.removed.lock().unwrap().clone();
    let kitchen_removal = removed.iter().find(|(r, _, _)| r == "!k1:x").unwrap();
    assert_eq!(kitchen_removal.1, "@olaf:x");
    assert!(
        kitchen_removal.2.contains("kitchen-floor-1") && kitchen_removal.2.contains("residents"),
        "{}",
        kitchen_removal.2
    );
}

#[test]
fn subtenants_count_in_the_kitchens_rooms_only() {
    let house: BTreeSet<String> = ["residents".to_owned()].into();
    let subtenants = ["subtenants".to_owned()];
    let rule = |p: &Plenum| room_rule(p, &house, &subtenants).unwrap();
    // the house plenum's room: its group, nobody else
    let r = rule(&house_with_group());
    assert_eq!((r.group.as_str(), r.require.len()), ("residents", 0));
    // a kitchen requiring the house's group: who lives here, subtenants too
    assert_eq!(rule(&kitchen3()).require, ["residents", "subtenants"]);
    // a private plenum (finance) requiring it: full members only
    let finance = Plenum {
        group: Some("finance".into()),
        require_group: Some("residents".into()),
        access: Access::Private,
        ..plenum("finance", "Finance plenum", "!fin:x")
    };
    assert_eq!(rule(&finance).require, ["residents"]);
    // a kitchen requiring another group, or none: as configured
    let guests = Plenum {
        require_group: Some("guests".into()),
        ..kitchen3()
    };
    assert_eq!(rule(&guests).require, ["guests"]);
    let open = Plenum {
        require_group: None,
        manage_room: true,
        ..kitchen3()
    };
    assert!(rule(&open).require.is_empty());
    // without subtenant groups configured: as before
    assert_eq!(
        room_rule(&kitchen3(), &house, &[]).unwrap().require,
        ["residents"]
    );
    // no group, no rule
    assert!(room_rule(&plenum("x", "X", "!x:x"), &house, &subtenants).is_none());
}

#[tokio::test]
async fn a_subtenant_is_invited_to_their_kitchen_and_never_to_the_house_room() {
    let mut e = managing(vec![house_with_group(), kitchen3()]);
    e.subtenant_groups = vec!["subtenants".into()];
    e.chat.members.lock().unwrap().extend([
        in_room("!k3:x", "@plenum-bot:x", true),
        in_room("!house:x", "@plenum-bot:x", true),
        // someone invited the subtenant into the house's room by hand
        in_room("!house:x", "@sub:x", false),
    ]);
    let people = |sub_groups: &[&str]| {
        vec![
            resident("anna", &["residents", "kitchen-floor-3"]),
            resident("sub", sub_groups),
            resident("finn", &["residents", "finance"]),
        ]
    };
    let groups: Vec<&str> = GROUPS.iter().copied().chain(["subtenants"]).collect();
    let now = at(2026, 10, 22, 10, 0);
    sync(
        &e,
        read(people(&["subtenants", "kitchen-floor-3"]), &groups, now),
        now,
    )
    .await;
    assert_eq!(
        members_of(&e, "!k3:x"),
        set_of(&["@plenum-bot:x", "@anna:x", "@sub:x"])
    );
    assert_eq!(
        members_of(&e, "!house:x"),
        set_of(&["@plenum-bot:x", "@anna:x", "@finn:x"])
    );
    // the subtenants group missing from the read: the kitchen is left alone, its room failed
    let later = at(2026, 10, 22, 10, 15);
    let partial = read(people(&["kitchen-floor-3"]), &GROUPS, later);
    let round = e.sync_members_after(Ok(partial), later).await;
    assert_eq!(round, Err("members: 1 room failed".to_owned()));
    assert!(members_of(&e, "!k3:x").contains("@sub:x"));
    // moved out (subtenants → former-residents): out of the kitchen too
    let later = at(2026, 10, 22, 10, 30);
    sync(
        &e,
        read(
            people(&["former-residents", "kitchen-floor-3"]),
            &groups,
            later,
        ),
        later,
    )
    .await;
    assert_eq!(
        members_of(&e, "!k3:x"),
        set_of(&["@plenum-bot:x", "@anna:x"])
    );
    let removed = e.chat.removed.lock().unwrap().clone();
    let out = removed.iter().find(|(r, _, _)| r == "!k3:x").unwrap();
    assert!(
        out.2.contains("in none of residents, subtenants"),
        "{}",
        out.2
    );
}

#[test]
fn a_subtenant_without_a_kitchen_yet_may_ask_for_a_link_and_write_to_the_bot() {
    let id = |s: &str| -> OwnedUserId { s.try_into().unwrap() };
    let mut e = managing(vec![house_with_group(), kitchen3()]);
    let only_subtenants = |e: &Engine<FakeWiki, FakeChat>| {
        let people = People::new(vec![
            resident("anna", &["residents"]),
            // just moved in: the kitchen's group comes later
            resident("sub", &["subtenants"]),
            resident("guest", &["guests"]),
        ]);
        let groups = e.managed_groups();
        // who may write to the bot (`DmAccounts::follow`) and link accounts (`linking`: active
        // people in one of the groups)
        let known = mxbot_common::rooms::known_accounts(&people, &groups);
        let mut asks: Vec<String> = people
            .active()
            .filter(|p| p.groups.iter().any(|g| groups.contains(g)))
            .map(|p| p.username.clone())
            .collect();
        asks.sort();
        (known, asks)
    };
    let (known, asks) = only_subtenants(&e);
    assert!(
        !known.contains(&id("@sub:x")),
        "no subtenant groups configured"
    );
    assert_eq!(asks, ["anna"]);
    e.subtenant_groups = vec!["subtenants".into()];
    let (known, asks) = only_subtenants(&e);
    assert!(known.contains(&id("@sub:x")) && known.contains(&id("@anna:x")));
    assert!(!known.contains(&id("@guest:x")));
    assert_eq!(asks, ["anna", "sub"]);
    // the members' read asks for the same groups
    assert!(e.managed_groups().contains("subtenants"));
}

#[tokio::test]
async fn the_admins_hear_of_the_end_of_a_stay_once_per_stage() {
    let mut t = setup(vec![house_with_group(), kitchen3()]);
    t.engine.me = Some("@plenum-bot:x".try_into().unwrap());
    t.engine.subtenant_groups = vec!["subtenants".into()];
    let groups: Vec<&str> = GROUPS.iter().copied().chain(["subtenants"]).collect();
    let people = |until: Option<NaiveDate>, active: bool| {
        let mut sub = resident("sub", &["subtenants", "kitchen-floor-3"]);
        sub.name = "Sam Sub".into();
        sub.stay_until = until;
        if !active {
            sub.active = false;
            sub.groups.clear();
        }
        vec![resident("anna", &["residents", "kitchen-floor-3"]), sub]
    };
    let nov30 = NaiveDate::from_ymd_opt(2026, 11, 30);
    let stays = |e: &Engine<FakeWiki, FakeChat>| -> Vec<String> {
        e.chat
            .admin_notes
            .lock()
            .unwrap()
            .iter()
            .filter(|(k, _)| k.starts_with("members-stay:"))
            .map(|(k, _)| k.clone())
            .collect()
    };
    // more than 14 days before: nothing
    let now = at(2026, 11, 15, 12, 0);
    sync(&t.engine, read(people(nov30, true), &groups, now), now).await;
    assert!(stays(&t.engine).is_empty());
    // 14 days before: once, however often the directory is read
    for h in [9, 10, 11] {
        let now = at(2026, 11, 16, h, 0);
        sync(&t.engine, read(people(nov30, true), &groups, now), now).await;
    }
    assert_eq!(
        stays(&t.engine),
        ["members-stay:sub:2026-11-30:soon:2026-11-16"]
    );
    let text = t.engine.chat.admin_notes.lock().unwrap()[0].1.clone();
    assert!(
        text.contains("sub (Sam Sub) ends in 14 days (30 Nov 2026"),
        "{text}"
    );
    // `!members` lists it
    let now = at(2026, 11, 16, 11, 0);
    let overview = t
        .engine
        .command_in(&room(), &anna(), Command::Members, now, Scope::AdminDm)
        .await;
    assert!(
        overview.contains("- sub (Sam Sub): until 30 Nov 2026 (ends in 14 days;"),
        "{overview}"
    );
    // a restart remembers it: nothing again
    restart(&mut t).await;
    t.engine.me = Some("@plenum-bot:x".try_into().unwrap());
    t.engine.subtenant_groups = vec!["subtenants".into()];
    let now = at(2026, 11, 20, 9, 0);
    sync(&t.engine, read(people(nov30, true), &groups, now), now).await;
    assert!(stays(&t.engine).is_empty());
    // the day in the bot's time zone: 00:30 in Berlin is still the 29th in UTC
    let now = at(2026, 11, 30, 0, 30);
    assert_eq!(
        now.date_naive(),
        NaiveDate::from_ymd_opt(2026, 11, 29).unwrap()
    );
    sync(&t.engine, read(people(nov30, true), &groups, now), now).await;
    assert_eq!(
        stays(&t.engine),
        ["members-stay:sub:2026-11-30:today:2026-11-30"]
    );
    // still active two days later: overdue, once; nobody is removed for it
    for d in [2, 3] {
        let now = at(2026, 12, d, 9, 0);
        sync(&t.engine, read(people(nov30, true), &groups, now), now).await;
    }
    assert_eq!(stays(&t.engine).len(), 2);
    assert!(stays(&t.engine)[1].contains(":overdue:2026-12-02"));
    assert!(t.engine.chat.removed.lock().unwrap().is_empty());
    let now = at(2026, 12, 3, 9, 0);
    let overview = t
        .engine
        .command_in(&room(), &anna(), Command::Members, now, Scope::AdminDm)
        .await;
    assert!(overview.contains("overdue: still active"), "{overview}");
    // extended: a new date starts again (quiet until two weeks before it)
    let jan31 = NaiveDate::from_ymd_opt(2027, 1, 31);
    let now = at(2027, 1, 17, 9, 0);
    sync(&t.engine, read(people(jan31, true), &groups, now), now).await;
    assert_eq!(stays(&t.engine).len(), 3);
    assert!(stays(&t.engine)[2].contains("2027-01-31:soon"));
    // deactivated: ignored; the attribute removed: forgotten
    let now = at(2027, 1, 31, 9, 0);
    sync(&t.engine, read(people(jan31, false), &groups, now), now).await;
    assert_eq!(stays(&t.engine).len(), 3);
    sync(&t.engine, read(people(None, true), &groups, now), now).await;
    assert_eq!(stays(&t.engine).len(), 3);
    assert!(t.engine.state.lock().await.stays.is_empty());
}

#[tokio::test]
async fn a_room_with_a_plenum_without_group_is_never_managed() {
    let e = managing(vec![plenum("house", "House plenum", "!house:x")]);
    e.chat
        .members
        .lock()
        .unwrap()
        .push(in_room("!house:x", "@eve:x", false));
    let now = at(2026, 10, 22, 10, 0);
    sync(
        &e,
        house_read(vec![resident("anna", &["residents"])], now),
        now,
    )
    .await;
    assert!(e.chat.removed.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_room_that_is_not_to_be_managed_is_left_as_it_is() {
    let e = managing(vec![
        Plenum {
            manage_room: false,
            ..house_with_group()
        },
        kitchen3(),
    ]);
    // Eve is in no group; Anna (house and kitchen) is in neither room yet
    e.chat.members.lock().unwrap().extend([
        in_room("!house:x", "@plenum-bot:x", true),
        in_room("!house:x", "@eve:x", false),
        in_room("!k3:x", "@plenum-bot:x", true),
        in_room("!k3:x", "@ben:x", false),
        in_room("!k3:x", "@eve:x", false),
    ]);
    let people = vec![
        resident("anna", &["residents", "kitchen-floor-3"]),
        resident("ben", &["residents", "kitchen-floor-3"]),
    ];
    let now = at(2026, 10, 22, 10, 0);
    sync(&e, house_read(people, now), now).await;
    // the house's room: nobody invited, nobody removed
    assert_eq!(
        members_of(&e, "!house:x"),
        set_of(&["@plenum-bot:x", "@eve:x"])
    );
    assert!(removed_from(&e, "!house:x").is_empty());
    // the kitchen's room still follows its group
    assert_eq!(
        members_of(&e, "!k3:x"),
        set_of(&["@plenum-bot:x", "@anna:x", "@ben:x"])
    );
    assert_eq!(removed_from(&e, "!k3:x"), ["@eve:x"]);
    // the admins see which room is left alone, and cannot confirm removals in it
    let dm: OwnedRoomId = "!dm:x".try_into().unwrap();
    let overview = e
        .command_in(&dm, &anna(), Command::Members, now, Scope::AdminDm)
        .await;
    assert!(
        overview.contains("Not managed (`manage_room = false`): House plenum"),
        "{overview}"
    );
    assert!(!overview.contains("Kitchen plenum 3rd floor"), "{overview}");
    let answer = e
        .command_in(
            &dm,
            &anna(),
            Command::ConfirmRemovals {
                room: "house".into(),
                digest: "1a2b3c4d".into(),
            },
            now,
            Scope::AdminDm,
        )
        .await;
    assert!(answer.contains("No room whose members I keep"), "{answer}");
}

fn kitchen3() -> Plenum {
    Plenum {
        group: Some("kitchen-floor-3".into()),
        require_group: Some("residents".into()),
        access: Access::Members,
        ..plenum("kitchen-floor-3", "Kitchen plenum 3rd floor", "!k3:x")
    }
}

#[tokio::test]
async fn a_kitchen_change_moves_the_rooms() {
    let mut k1 = kitchen();
    k1.require_group = Some("residents".into());
    let e = managing(vec![house_with_group(), k1, kitchen3()]);
    e.chat.members.lock().unwrap().extend([
        in_room("!k1:x", "@d:x", false),
        in_room("!house:x", "@d:x", false),
    ]);
    let now = at(2026, 10, 22, 10, 0);
    sync(
        &e,
        house_read(vec![resident("d", &["residents", "kitchen-floor-3"])], now),
        now,
    )
    .await;
    assert_eq!(removed_from(&e, "!k1:x"), ["@d:x"]);
    assert!(removed_from(&e, "!house:x").is_empty());
    assert!(members_of(&e, "!k3:x").contains("@d:x"));
}

#[tokio::test]
async fn a_deactivated_person_is_removed_and_the_admins_told_once() {
    let e = managing(vec![house_with_group(), kitchen()]);
    e.chat.members.lock().unwrap().extend([
        in_room("!house:x", "@f:x", false),
        in_room("!house:x", "@g:x", false),
        in_room("!k1:x", "@f:x", false),
    ]);
    let mut f = resident("f", &[]);
    f.active = false;
    let people = || vec![f.clone(), resident("g", &["residents"])];
    let now = at(2026, 10, 22, 10, 0);
    sync(&e, house_read(people(), now), now).await;
    assert_eq!(removed_from(&e, "!house:x"), ["@f:x"]);
    assert_eq!(removed_from(&e, "!k1:x"), ["@f:x"]);
    let notes = admin_notes(&e);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].contains("f is deactivated")
            && notes[0].contains("still active")
            && notes[0].contains("OPERATIONS.md"),
        "{}",
        notes[0]
    );
    // back in a room (re-joined by hand): removed again, the admins not told again
    e.chat
        .members
        .lock()
        .unwrap()
        .push(in_room("!house:x", "@f:x", false));
    let now = at(2026, 10, 22, 10, 15);
    sync(&e, house_read(people(), now), now).await;
    assert_eq!(removed_from(&e, "!house:x"), ["@f:x", "@f:x"]);
    assert_eq!(admin_notes(&e).len(), 1);
    assert!(e.state.lock().await.people.deactivated.contains("f"));
}

#[tokio::test]
async fn many_removals_wait_for_an_admin() {
    let e = managing(vec![house_with_group()]);
    e.chat
        .aliases
        .lock()
        .unwrap()
        .push(("#house-plenum:x".into(), "!house:x".into()));
    for who in ["@a:x", "@b:x", "@c:x", "@d:x", "@e:x", "@f:x"] {
        e.chat
            .members
            .lock()
            .unwrap()
            .push(in_room("!house:x", who, false));
    }
    // a wrong read: only a, b and a newcomer live here; four would go at once
    let people = || {
        vec![
            resident("a", &["residents"]),
            resident("b", &["residents"]),
            resident("new", &["residents"]),
        ]
    };
    for minutes in [0, 15] {
        let now = at(2026, 10, 22, 10, minutes);
        sync(&e, house_read(people(), now), now).await;
    }
    assert!(e.chat.removed.lock().unwrap().is_empty());
    // invitations still go out
    assert!(members_of(&e, "!house:x").contains("@new:x"));
    let notes = admin_notes(&e);
    assert_eq!(notes.len(), 1, "told once: {notes:?}");
    let digest = e.state.lock().await.rooms["!house:x"]
        .hold
        .as_ref()
        .unwrap()
        .digest();
    assert!(
        notes[0].contains("4 removals held")
            && notes[0].contains(&format!("!members confirm house {digest}")),
        "{}",
        notes[0]
    );
    let admin = Sender {
        id: "@admin:x".try_into().unwrap(),
        name: "Admin".into(),
    };
    let now = at(2026, 10, 22, 10, 20);
    let dm: OwnedRoomId = "!admin-dm:x".try_into().unwrap();
    // not in a room, not for an unknown room
    let a = e
        .command(&room(), &admin, cmd("!members confirm house"), now)
        .await;
    assert!(a.contains("direct chat"), "{a}");
    let a = e
        .command_in(
            &dm,
            &admin,
            cmd("!members confirm nowhere"),
            now,
            Scope::AdminDm,
        )
        .await;
    assert!(a.contains("No room"), "{a}");
    let a = e
        .command_in(&dm, &admin, cmd("!members"), now, Scope::AdminDm)
        .await;
    assert!(
        a.contains("4 removals held") && a.contains(&format!("`{digest}`")),
        "{a}"
    );
    // without the digest, or another one: nothing is confirmed, the plan is shown
    for wrong in ["!members confirm house", "!members confirm house 00000000"] {
        let a = e
            .command_in(&dm, &admin, cmd(wrong), now, Scope::AdminDm)
            .await;
        assert!(
            a.contains("nothing was confirmed")
                && a.contains(&digest)
                && a.contains("@c:x, @d:x, @e:x, @f:x"),
            "{a}"
        );
        assert!(
            !e.state.lock().await.rooms["!house:x"]
                .hold
                .as_ref()
                .unwrap()
                .confirmed
        );
    }
    assert!(e.chat.removed.lock().unwrap().is_empty());
    // confirmed by its alias and digest: carried out at once with the last read
    let a = e
        .command_in(
            &dm,
            &admin,
            cmd(&format!("!members confirm #house-plenum:x {digest}")),
            now,
            Scope::AdminDm,
        )
        .await;
    assert!(
        a.contains("carried out: removed @c:x, @d:x, @e:x, @f:x."),
        "{a}"
    );
    assert_eq!(
        removed_from(&e, "!house:x"),
        ["@c:x", "@d:x", "@e:x", "@f:x"]
    );
    assert!(e.state.lock().await.rooms["!house:x"].hold.is_none());
    let a = e
        .command_in(
            &dm,
            &admin,
            cmd(&format!("!members confirm house {digest}")),
            now,
            Scope::AdminDm,
        )
        .await;
    assert!(a.contains("Nothing is held"), "{a}");
}

/// Held removals the admins could not be told of: nobody would know that they wait, so the
/// round ends as failed; the next one tells them and is good again.
#[tokio::test]
async fn a_hold_the_admins_could_not_be_told_of_ends_the_round_as_failed() {
    let e = managing(vec![house_with_group()]);
    for who in ["@a:x", "@b:x", "@c:x", "@d:x"] {
        e.chat
            .members
            .lock()
            .unwrap()
            .push(in_room("!house:x", who, false));
    }
    let people = || vec![resident("a", &["residents"])];
    *e.chat.fail.lock().unwrap() = true;
    let now = at(2026, 10, 22, 10, 0);
    let round = e
        .sync_members_after(Ok(house_read(people(), now)), now)
        .await;
    assert_eq!(round, Err("members: 1 admin notice failed".to_owned()));
    assert!(e.chat.removed.lock().unwrap().is_empty());
    *e.chat.fail.lock().unwrap() = false;
    for minutes in [15, 30] {
        let now = at(2026, 10, 22, 10, minutes);
        sync(&e, house_read(people(), now), now).await;
    }
    let notes = admin_notes(&e);
    assert_eq!(notes.len(), 1, "told once: {notes:?}");
    assert!(notes[0].contains("3 removals held"), "{}", notes[0]);
    assert!(e.chat.removed.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_confirmation_is_for_the_plan_it_saw() {
    let e = managing(vec![house_with_group()]);
    for who in ["@a:x", "@b:x", "@c:x", "@d:x", "@e:x"] {
        e.chat
            .members
            .lock()
            .unwrap()
            .push(in_room("!house:x", who, false));
    }
    let now = at(2026, 10, 22, 10, 0);
    sync(
        &e,
        house_read(vec![resident("a", &["residents"])], now),
        now,
    )
    .await;
    assert_eq!(admin_notes(&e).len(), 1);
    {
        let mut st = e.state.lock().await;
        let room = st.rooms.get_mut("!house:x").unwrap();
        let digest = room.hold.as_ref().unwrap().digest();
        assert_eq!(room.confirm(&digest), Confirm::Confirmed);
    }
    // the next read is different (b came back): a new plan, held and told anew
    let people = vec![resident("a", &["residents"]), resident("b", &["residents"])];
    let now = at(2026, 10, 22, 10, 15);
    // c, d, e: three of five is still more than two
    sync(&e, house_read(people.clone(), now), now).await;
    assert!(e.chat.removed.lock().unwrap().is_empty());
    assert_eq!(admin_notes(&e).len(), 2);
    // the plan shrinks within the limit: the hold ends by itself
    let mut more = people;
    more.push(resident("c", &["residents"]));
    let now = at(2026, 10, 22, 10, 30);
    sync(&e, house_read(more, now), now).await;
    assert_eq!(removed_from(&e, "!house:x"), ["@d:x", "@e:x"]);
    assert!(e.state.lock().await.rooms["!house:x"].hold.is_none());
}

/// The guard against removing many at once at its edges: in a room of `humans` (but the
/// bot and the kept accounts), of whom `leaving` are no longer in the group, they go while
/// they are at most `max(2, humans / 5)`; one more and nobody goes, the admins are told
/// once. A directory that cannot be read removes nobody, however few.
#[tokio::test]
async fn the_mass_removal_guard_at_its_edges() {
    // (humans, leaving, limit, they go)
    for (humans, leaving, limit, go) in [
        // small rooms: two go, even all of a room of two
        (1, 1, 2, true),
        (2, 2, 2, true),
        (3, 2, 2, true),
        (3, 3, 2, false),
        (9, 2, 2, true),
        (9, 3, 2, false),
        // exactly 20 %, and one more
        (10, 2, 2, true),
        (10, 3, 2, false),
        (14, 2, 2, true),
        (14, 3, 2, false),
        (15, 3, 3, true),
        (15, 4, 3, false),
        (25, 5, 5, true),
        (25, 6, 5, false),
        // nobody to remove
        (0, 0, 2, true),
        (4, 0, 2, true),
    ] {
        let case = format!("{humans} people, {leaving} leaving");
        let e = managing(vec![kitchen()]);
        for i in 0..humans {
            e.chat
                .members
                .lock()
                .unwrap()
                .push(in_room("!k1:x", &format!("@p{i}:x"), false));
        }
        let people = (leaving..humans)
            .map(|i| resident(&format!("p{i}"), &["kitchen-floor-1"]))
            .collect();
        let now = at(2026, 10, 22, 10, 0);
        sync(&e, house_read(people, now), now).await;
        let removed = removed_from(&e, "!k1:x");
        let notes = admin_notes(&e);
        let hold = e
            .state
            .lock()
            .await
            .rooms
            .get("!k1:x")
            .and_then(|r| r.hold.clone());
        if go {
            assert_eq!(removed.len(), leaving, "{case}");
            assert!(notes.is_empty(), "{case}: {notes:?}");
            assert!(hold.is_none(), "{case}");
        } else {
            assert!(removed.is_empty(), "{case}: {removed:?}");
            assert_eq!(notes.len(), 1, "{case}: {notes:?}");
            assert!(
                notes[0].contains(&format!(
                    "{leaving} removals held** in Kitchen plenum 1st floor (!k1:x): more \
                     than {limit} at once ({humans} people in the room)"
                )),
                "{case}: {}",
                notes[0]
            );
            assert_eq!(hold.map(|h| h.accounts.len()), Some(leaving), "{case}");
        }
    }
    // the directory cannot be read (the read failed, or the last good one is too old):
    // nobody goes, not even one of three
    let e = managing(vec![kitchen()]);
    for who in ["@p0:x", "@p1:x", "@p2:x"] {
        e.chat
            .members
            .lock()
            .unwrap()
            .push(in_room("!k1:x", who, false));
    }
    let people = || {
        vec![
            resident("p1", &["kitchen-floor-1"]),
            resident("p2", &["kitchen-floor-1"]),
        ]
    };
    let now = at(2026, 10, 22, 10, 0);
    assert!(e
        .sync_members_after(Err(anyhow::anyhow!("reading the directory: 503")), now)
        .await
        .is_err());
    let old = house_read(people(), now - Duration::minutes(61));
    assert!(e.sync_members(&old, now).await.is_err());
    assert!(removed_from(&e, "!k1:x").is_empty());
    assert!(admin_notes(&e).is_empty());
    // read again: the one goes
    sync(&e, house_read(people(), now), now).await;
    assert_eq!(removed_from(&e, "!k1:x"), ["@p0:x"]);
}

#[tokio::test]
async fn a_restart_between_rounds_repeats_nothing() {
    let mut t = setup(vec![house_with_group(), kitchen()]);
    t.engine.me = Some("@plenum-bot:x".try_into().unwrap());
    t.engine.chat.members.lock().unwrap().extend([
        in_room("!house:x", "@old:x", false),
        in_room("!house:x", "@u:x", false),
        in_room("!k1:x", "@a:x", false),
    ]);
    // u's handover is told once
    let people = || {
        vec![
            resident("a", &["residents", "kitchen-floor-1"]),
            resident("b", &["residents", "kitchen-floor-1"]),
            linked(resident("u", &["residents"]), "@u:matrix.org", true),
        ]
    };
    let now = at(2026, 10, 22, 10, 0);
    sync(&t.engine, house_read(people(), now), now).await;
    assert_eq!(removed_from(&t.engine, "!house:x"), ["@old:x"]);
    let members = t.engine.chat.members.lock().unwrap().clone();
    assert_eq!(t.engine.chat.dms.lock().unwrap().len(), 1);
    // each room's state was saved on its own
    let saved = State::load(&t._dir.path().join("state.json"))
        .await
        .unwrap();
    assert!(saved.rooms.contains_key("!house:x") && saved.rooms.contains_key("!k1:x"));
    restart(&mut t).await;
    t.engine.me = Some("@plenum-bot:x".try_into().unwrap());
    *t.engine.chat.members.lock().unwrap() = members.clone();
    let now = at(2026, 10, 22, 10, 15);
    sync(&t.engine, house_read(people(), now), now).await;
    assert_eq!(*t.engine.chat.members.lock().unwrap(), members);
    assert!(t.engine.chat.removed.lock().unwrap().is_empty());
    assert!(t.engine.chat.dms.lock().unwrap().is_empty());
    assert!(t.engine.chat.admin_notes.lock().unwrap().is_empty());
}
