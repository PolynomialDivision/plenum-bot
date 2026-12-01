//! Asking to choose an account, the handovers and the admins' notices (handovers.rs).

use super::*;
use crate::engine::handovers::{
    conflict_notice, deactivated_notice, invalid_notice, unreachable_line, unreachable_notice,
};

#[test]
fn names_from_the_directory_stay_text_in_the_admins_notices() {
    const ODD: &str = "**eve**_[site](https://evil.example)";
    let mut eve = unchosen("eve", &["subtenants"]);
    eve.username = ODD.into();
    eve.choice = Choice::Account("@eve:elsewhere.example".try_into().unwrap());
    let account: OwnedUserId = "@eve:x".try_into().unwrap();
    let rooms: BTreeSet<String> = ["House".to_owned()].into();
    for text in [
        conflict_notice(&account, &[ODD, "ben"]),
        unreachable_notice(
            &[unreachable_line(&eve, Contact::Unchosen, &rooms)].into(),
            true,
        ),
        invalid_notice(&eve, Invalid::NotTheirs, None),
        deactivated_notice(&eve, &rooms),
    ] {
        let (html, mentions) = shown(&text);
        assert!(html.contains(ODD), "{html}");
        assert_eq!(mentions, serde_json::json!({}), "{text}");
    }
}

#[tokio::test]
async fn only_the_chosen_account_is_invited_and_the_others_stay_for_the_handover() {
    let mut e = managing(vec![house_with_group()]);
    e.ask_to_choose = true;
    e.choose_url = Some("https://login.x/flow/".into());
    // B joined with the house account on their own before choosing a link
    e.chat.members.lock().unwrap().extend([
        in_room("!house:x", "@plenum-bot:x", true),
        in_room("!house:x", "@b:x", false),
    ]);
    let people = || {
        vec![
            resident("z", &["residents"]),
            // A: only the house account, nothing chosen
            unchosen("a", &["residents"]),
            // B: chose a link
            linked(unchosen("b", &["residents"]), "@b:matrix.org", true),
            // C: two links and the house account, chose one
            linked(
                linked(unchosen("c", &["residents"]), "@c:matrix.org", false),
                "@c:example.org",
                true,
            ),
        ]
    };
    let now = at(2026, 10, 22, 10, 0);
    sync(&e, house_read(people(), now), now).await;
    assert_eq!(
        members_of(&e, "!house:x"),
        set_of(&[
            "@plenum-bot:x",
            "@z:x",
            "@b:x",
            "@b:matrix.org",
            "@c:example.org"
        ])
    );
    assert!(e.chat.removed.lock().unwrap().is_empty());
    // A is asked once, in German, at the house account, with the flow's address
    let dms = asked(&e);
    assert_eq!(dms.len(), 1, "{dms:?}");
    assert_eq!(dms[0].0, "@a:x");
    assert!(
        dms[0].1.contains("https://login.x/flow/") && dms[0].1.contains("!link a"),
        "{}",
        dms[0].1
    );
    assert!(dms[0].1.contains("House plenum"), "{}", dms[0].1);
    // B hears at the chosen link that the house account goes after the handover
    let told = handover_dms(&e);
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0].0, "@b:matrix.org");
    // C's other accounts joining on their own stay for the handover
    e.chat.members.lock().unwrap().extend([
        in_room("!house:x", "@c:matrix.org", false),
        in_room("!house:x", "@c:x", false),
    ]);
    let now = at(2026, 10, 22, 10, 15);
    sync(&e, house_read(people(), now), now).await;
    assert!(e.chat.removed.lock().unwrap().is_empty());
    assert_eq!(handover_dms(&e).len(), 2);
    // nobody is invited twice, nor asked again within two weeks
    let invited = e.chat.members.lock().unwrap().len();
    let now = at(2026, 11, 4, 10, 0);
    sync(&e, house_read(people(), now), now).await;
    assert_eq!(e.chat.members.lock().unwrap().len(), invited);
    assert_eq!(asked(&e).len(), 1);
    assert_eq!(handover_dms(&e).len(), 2);
    // two weeks later: asked again, three times at most
    for now in [
        at(2026, 11, 5, 10, 0),
        at(2026, 11, 19, 10, 0),
        at(2026, 12, 3, 10, 0),
    ] {
        sync(&e, house_read(people(), now), now).await;
    }
    assert_eq!(asked(&e).len(), 3);
    assert_eq!(e.state.lock().await.people.asked["u-a"].times, 3);
}

/// A request to choose and a handover notice while the server cannot say whether the
/// person's chat is private: not counted as tried (before: counted, the handover never
/// told), both go out in the next round.
#[tokio::test]
async fn notices_to_people_whose_chat_the_server_cannot_judge_go_out_next_round() {
    let mut e = managing(vec![house_with_group()]);
    e.ask_to_choose = true;
    e.choose_url = Some("https://login.x/flow/".into());
    // B joined with the house account before choosing a link: it goes after the handover
    e.chat.members.lock().unwrap().extend([
        in_room("!house:x", "@plenum-bot:x", true),
        in_room("!house:x", "@b:x", false),
    ]);
    let people = || {
        vec![
            resident("z", &["residents"]),
            unchosen("a", &["residents"]),
            linked(unchosen("b", &["residents"]), "@b:matrix.org", true),
        ]
    };
    *e.chat.unsure.lock().unwrap() = vec!["@a:x".into(), "@b:matrix.org".into()];
    let now = at(2026, 10, 22, 10, 0);
    sync(&e, house_read(people(), now), now).await;
    assert!(asked(&e).is_empty());
    assert!(handover_dms(&e).is_empty());

    e.chat.unsure.lock().unwrap().clear();
    let now = at(2026, 10, 22, 10, 15);
    sync(&e, house_read(people(), now), now).await;
    assert_eq!(asked(&e).len(), 1, "asked once the server can say");
    assert_eq!(handover_dms(&e).len(), 1, "told once the server can say");
    assert_eq!(e.state.lock().await.people.asked["u-a"].times, 1);
}

/// The requests to choose an account: (account, text).
fn asked(e: &Engine<FakeWiki, FakeChat>) -> Vec<(String, String)> {
    dms_keyed(e, "members-ask:")
}

/// The notices of a handover: (account, text).
fn handover_dms(e: &Engine<FakeWiki, FakeChat>) -> Vec<(String, String)> {
    dms_keyed(e, "members-handover:")
}

fn dms_keyed(e: &Engine<FakeWiki, FakeChat>, prefix: &str) -> Vec<(String, String)> {
    e.chat
        .dms
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, _, key)| key.starts_with(prefix))
        .map(|(to, text, _)| (to.clone(), text.clone()))
        .collect()
}

/// `account` accepts its invitation to `room`.
fn accept(e: &Engine<FakeWiki, FakeChat>, room: &str, account: &str) {
    for (r, m) in e.chat.members.lock().unwrap().iter_mut() {
        if r == room && m.id == account {
            m.joined = true;
        }
    }
}

#[tokio::test]
async fn without_ask_to_choose_nobody_is_written_to() {
    let e = managing(vec![house_with_group()]);
    let now = at(2026, 10, 22, 10, 0);
    sync(
        &e,
        house_read(vec![unchosen("a", &["residents"])], now),
        now,
    )
    .await;
    assert!(e.chat.dms.lock().unwrap().is_empty());
    assert!(members_of(&e, "!house:x").is_empty());
}

#[tokio::test]
async fn person_h_switching_keeps_the_old_account_for_the_handover_and_back_again() {
    let mut e = managing(vec![house_with_group()]);
    e.choose_url = Some("https://login.x/flow/".into());
    e.chat
        .members
        .lock()
        .unwrap()
        .push(in_room("!house:x", "@h:x", false));
    let before = linked(resident("h", &["residents"]), "@h:matrix.org", false);
    let after = linked(unchosen("h", &["residents"]), "@h:matrix.org", true);
    let now = at(2026, 10, 22, 10, 0);
    sync(&e, house_read(vec![before.clone()], now), now).await;
    assert_eq!(members_of(&e, "!house:x"), set_of(&["@h:x"]));
    assert!(handover_dms(&e).is_empty());
    // the switch: the link is invited, the house account stays, and they hear until when
    // (30 days at most while the link has not joined)
    let switched = at(2026, 10, 22, 10, 15);
    sync(&e, house_read(vec![after.clone()], switched), switched).await;
    assert_eq!(
        members_of(&e, "!house:x"),
        set_of(&["@h:x", "@h:matrix.org"])
    );
    let told = handover_dms(&e);
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0].0, "@h:matrix.org");
    for part in [
        "Dein Konto für die Hausräume ist jetzt @h:matrix.org",
        "@h:x bleibt noch bis spätestens 21.11.2026, 09:15 Uhr in House plenum",
        "Nimm die Einladung an @h:matrix.org an: 7 Tage danach",
        "„Matrix-Konten“ (https://login.x/flow/)",
    ] {
        assert!(told[0].1.contains(part), "{part}: {}", told[0].1);
    }
    let a = overview(&e, switched).await;
    assert!(
        a.contains(
            "- House plenum: @h:x → @h:matrix.org, until 21 Nov 2026 09:15 (invited, not \
             joined yet)"
        ),
        "{a}"
    );
    // told once; the link joins three days later: a week from then
    let now = at(2026, 10, 25, 12, 0);
    sync(&e, house_read(vec![after.clone()], now), now).await;
    accept(&e, "!house:x", "@h:matrix.org");
    sync(&e, house_read(vec![after.clone()], now), now).await;
    assert_eq!(handover_dms(&e).len(), 1);
    assert!(overview(&e, now).await.contains("until 1 Nov 2026 12:00"));
    let now = at(2026, 11, 1, 11, 59);
    sync(&e, house_read(vec![after.clone()], now), now).await;
    assert!(e.chat.removed.lock().unwrap().is_empty());
    let now = at(2026, 11, 1, 12, 0);
    sync(&e, house_read(vec![after.clone()], now), now).await;
    assert_eq!(members_of(&e, "!house:x"), set_of(&["@h:matrix.org"]));
    let removed = e.chat.removed.lock().unwrap().clone();
    assert_eq!(removed.len(), 1);
    assert_eq!(
        removed[0].2,
        "Ersetzt durch dein gewähltes Konto @h:matrix.org (Einstellungen → Matrix-Konten)"
    );
    assert!(!overview(&e, now).await.contains("Handovers"));
    // back to the house account: invited again, the link hands over, told again
    let now = at(2026, 11, 3, 10, 0);
    sync(&e, house_read(vec![before.clone()], now), now).await;
    assert_eq!(
        members_of(&e, "!house:x"),
        set_of(&["@h:x", "@h:matrix.org"])
    );
    let told = handover_dms(&e);
    assert_eq!(told.len(), 2, "{told:?}");
    assert_eq!(told[1].0, "@h:x");
    assert!(told[1].1.contains("@h:matrix.org bleibt"), "{}", told[1].1);
    assert!(told[1].1.contains("Nimm die Einladung an"), "{}", told[1].1);
    // they leave with both: neither is invited again (no loop)
    e.chat.members.lock().unwrap().clear();
    for minutes in [15, 30] {
        let now = at(2026, 11, 3, 10, minutes);
        sync(&e, house_read(vec![before.clone()], now), now).await;
    }
    assert!(members_of(&e, "!house:x").is_empty());
    assert_eq!(e.chat.removed.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_handover_goes_on_after_a_restart_and_is_told_once() {
    let mut t = setup(vec![house_with_group()]);
    t.engine.me = Some("@plenum-bot:x".try_into().unwrap());
    // chose the link before this image; both accounts are in the room
    t.engine.chat.members.lock().unwrap().extend([
        in_room("!house:x", "@h:x", false),
        in_room("!house:x", "@h:matrix.org", false),
    ]);
    let people = || vec![linked(unchosen("h", &["residents"]), "@h:matrix.org", true)];
    let start = at(2026, 10, 22, 10, 0);
    sync(&t.engine, house_read(people(), start), start).await;
    assert!(t.engine.chat.removed.lock().unwrap().is_empty());
    let told = handover_dms(&t.engine);
    assert_eq!(told.len(), 1);
    // the link is in the room already: only the date, no word of invitations
    assert!(
        told[0]
            .1
            .contains("@h:x bleibt noch bis spätestens 29.10.2026, 09:00 Uhr")
            && !told[0].1.contains("Einladung"),
        "{}",
        told[0].1
    );
    let members = t.engine.chat.members.lock().unwrap().clone();
    restart(&mut t).await;
    t.engine.me = Some("@plenum-bot:x".try_into().unwrap());
    *t.engine.chat.members.lock().unwrap() = members;
    let now = at(2026, 10, 25, 10, 0);
    sync(&t.engine, house_read(people(), now), now).await;
    assert!(t.engine.chat.removed.lock().unwrap().is_empty());
    assert!(t.engine.chat.dms.lock().unwrap().is_empty());
    let now = at(2026, 10, 29, 10, 0);
    sync(&t.engine, house_read(people(), now), now).await;
    assert_eq!(removed_from(&t.engine, "!house:x"), ["@h:x"]);
}

/// One round, as the members' loop runs it, of the house room with `people`.
async fn house_round(e: &Engine<FakeWiki, FakeChat>, people: Vec<DirPerson>, now: DateTime<Utc>) {
    sync(e, house_read(people, now), now).await;
}

#[tokio::test]
async fn the_upgrade_invites_the_chosen_account_again_and_says_so() {
    let e = managing(vec![house_with_group()]);
    // an older bot invited the link and it declined: only the house account is here
    e.state
        .lock()
        .await
        .rooms
        .entry("!house:x".into())
        .or_default()
        .invited
        .extend(["@h:x".to_owned(), "@h:matrix.org".to_owned()]);
    e.chat
        .members
        .lock()
        .unwrap()
        .push(in_room("!house:x", "@h:x", false));
    let h = || vec![linked(unchosen("h", &["residents"]), "@h:matrix.org", true)];
    let start = at(2026, 10, 22, 10, 0);
    house_round(&e, h(), start).await;
    assert_eq!(
        members_of(&e, "!house:x"),
        set_of(&["@h:x", "@h:matrix.org"]),
        "invited once more"
    );
    // the message says what is: an invitation is waiting
    let told = handover_dms(&e);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0]
            .1
            .contains("Nimm die Einladung an @h:matrix.org an: 7 Tage danach"),
        "{}",
        told[0].1
    );
    assert!(!told[0].1.contains("weder drin"), "{}", told[0].1);
    // declined once more: not invited again, and the house account stays past the end
    e.chat
        .members
        .lock()
        .unwrap()
        .retain(|(_, m)| m.id != "@h:matrix.org");
    for days in [1, 31, 60] {
        let now = start + Duration::days(days);
        house_round(&e, h(), now).await;
    }
    assert_eq!(members_of(&e, "!house:x"), set_of(&["@h:x"]));
    assert!(e.chat.removed.lock().unwrap().is_empty());
    let a = overview(&e, start + Duration::days(60)).await;
    assert!(
        a.contains(
            "@h:x → @h:matrix.org, until 21 Nov 2026 09:00 (declined or left after the \
             handover's invitation, past the end: the old account stays until it is)"
        ),
        "{a}"
    );
}

#[tokio::test]
async fn a_chosen_account_that_cannot_be_invited_never_costs_the_old_one() {
    let e = managing(vec![house_with_group()]);
    // every invitation of the link to the room fails (its server may not join, say)
    e.chat
        .uninvitable
        .lock()
        .unwrap()
        .push("@h:matrix.org".into());
    e.chat
        .members
        .lock()
        .unwrap()
        .push(in_room("!house:x", "@h:x", false));
    let h = || vec![linked(unchosen("h", &["residents"]), "@h:matrix.org", true)];
    let start = at(2026, 10, 22, 10, 0);
    house_round(&e, h(), start).await;
    let told = handover_dms(&e);
    assert_eq!(told.len(), 1, "{told:?}");
    for part in [
        "In House plenum ist @h:matrix.org gerade weder drin noch eingeladen",
        "dort bleibt @h:x, bis @h:matrix.org im Raum ist",
    ] {
        assert!(told[0].1.contains(part), "{part}: {}", told[0].1);
    }
    assert!(!told[0].1.contains("Nimm die Einladung"), "{}", told[0].1);
    // tried again a day apart, past the end too: the house account stays
    for days in [1, 2, 31, 45] {
        house_round(&e, h(), start + Duration::days(days)).await;
    }
    assert_eq!(members_of(&e, "!house:x"), set_of(&["@h:x"]));
    assert!(e.chat.removed.lock().unwrap().is_empty());
    let a = overview(&e, start + Duration::days(45)).await;
    assert!(
        a.contains("(its invitation failed, past the end: the old account stays until it is)"),
        "{a}"
    );
    // it works at last: invited, and the house account goes in the next round
    e.chat.uninvitable.lock().unwrap().clear();
    let now = start + Duration::days(46);
    house_round(&e, h(), now).await;
    assert_eq!(
        members_of(&e, "!house:x"),
        set_of(&["@h:x", "@h:matrix.org"])
    );
    house_round(&e, h(), now + Duration::minutes(15)).await;
    assert_eq!(members_of(&e, "!house:x"), set_of(&["@h:matrix.org"]));
}

#[tokio::test]
async fn many_handovers_ending_at_once_wait_for_an_admin() {
    let e = managing(vec![house_with_group()]);
    let names = ["a", "b", "c", "d", "e"];
    for n in names {
        e.chat.members.lock().unwrap().extend([
            in_room("!house:x", &format!("@{n}:x"), false),
            in_room("!house:x", &format!("@{n}:matrix.org"), false),
        ]);
    }
    let people = || {
        names
            .iter()
            .map(|n| {
                linked(
                    unchosen(n, &["residents"]),
                    &format!("@{n}:matrix.org"),
                    true,
                )
            })
            .collect::<Vec<_>>()
    };
    let now = at(2026, 10, 22, 10, 0);
    sync(&e, house_read(people(), now), now).await;
    assert_eq!(handover_dms(&e).len(), 5);
    let now = at(2026, 10, 29, 10, 0);
    sync(&e, house_read(people(), now), now).await;
    assert!(e.chat.removed.lock().unwrap().is_empty());
    let notes = admin_notes(&e);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].contains("5 removals held")
            && notes[0].contains("@a:x (handed over to @a:matrix.org)"),
        "{}",
        notes[0]
    );
}

#[tokio::test]
async fn an_unusable_choice_and_a_claimed_account_change_nothing_and_the_admins_hear_once() {
    let e = managing(vec![house_with_group()]);
    // the shared account: two people claim it, it stays where it is
    e.chat.members.lock().unwrap().extend([
        in_room("!house:x", "@shared:matrix.org", false),
        in_room("!house:x", "@i:x", false),
    ]);
    let mut i = unchosen("i", &["residents"]);
    i.choice = Choice::Account("@i:matrix.org".try_into().unwrap()); // not one of theirs
    let people = || {
        vec![
            i.clone(),
            linked(resident("j", &["residents"]), "@shared:matrix.org", false),
            linked(unchosen("k", &[]), "@shared:matrix.org", false),
        ]
    };
    for minutes in [0, 15] {
        let now = at(2026, 10, 22, 10, minutes);
        sync(&e, house_read(people(), now), now).await;
    }
    assert!(e.chat.removed.lock().unwrap().is_empty());
    assert_eq!(
        members_of(&e, "!house:x"),
        set_of(&["@shared:matrix.org", "@i:x", "@j:x"])
    );
    // once each: the account two claim, who cannot be invited, the unusable choice
    let notes = admin_notes(&e);
    assert_eq!(notes.len(), 3, "{notes:?}");
    assert!(
        notes[0].contains("@shared:matrix.org is a Matrix account of j and k"),
        "{}",
        notes[0]
    );
    assert!(
        notes[1].contains("1 person cannot be invited")
            && notes[1].contains("- i (their choice cannot be used): House plenum"),
        "{}",
        notes[1]
    );
    assert!(
        notes[2].contains("i chose @i:matrix.org") && notes[2].contains("one of their links"),
        "{}",
        notes[2]
    );
}

#[tokio::test]
async fn a_claimed_account_nobody_here_belongs_to_goes() {
    // olaf moved out; the link he and ben (not in the kitchen) both claim is in the kitchen
    let mut k = kitchen();
    k.require_group = Some("residents".into());
    let e = managing(vec![house_with_group(), k]);
    e.chat.members.lock().unwrap().extend([
        in_room("!k1:x", "@shared:matrix.org", false),
        in_room("!k1:x", "@anna:x", false),
        in_room("!house:x", "@shared:matrix.org", false),
    ]);
    let people = || {
        vec![
            resident("anna", &["residents", "kitchen-floor-1"]),
            linked(
                resident("olaf", &["former-residents", "kitchen-floor-1"]),
                "@shared:matrix.org",
                false,
            ),
            linked(resident("ben", &["residents"]), "@shared:matrix.org", false),
        ]
    };
    for minutes in [0, 15] {
        let now = at(2026, 10, 22, 10, minutes);
        sync(&e, house_read(people(), now), now).await;
    }
    assert_eq!(removed_from(&e, "!k1:x"), ["@shared:matrix.org"]);
    // ben belongs in the house's room: there it stays
    assert!(removed_from(&e, "!house:x").is_empty());
    let notes = admin_notes(&e);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("of ben and olaf"), "{}", notes[0]);
}

#[tokio::test]
async fn the_admins_hear_who_cannot_be_invited_when_the_list_grows() {
    let e = managing(vec![house_with_group(), kitchen()]);
    let mut people = vec![
        unchosen("a", &["residents", "kitchen-floor-1"]),
        unchosen("b", &["residents"]),
    ];
    let now = at(2026, 10, 22, 10, 0);
    sync(&e, house_read(people.clone(), now), now).await;
    let notes = admin_notes(&e);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].contains("2 people cannot be invited")
            && notes[0].contains("- a (has not chosen): House plenum, Kitchen plenum 1st floor")
            && notes[0].contains("- b (has not chosen): House plenum")
            && notes[0].contains("ask_to_choose` is off"),
        "{}",
        notes[0]
    );
    // the same list: nothing new; b chose: no news either
    let now = at(2026, 10, 22, 10, 15);
    sync(&e, house_read(people.clone(), now), now).await;
    people[1] = resident("b", &["residents"]);
    let now = at(2026, 10, 22, 10, 30);
    sync(&e, house_read(people.clone(), now), now).await;
    assert_eq!(admin_notes(&e).len(), 1);
    // c is new: the whole list again
    people.push(unchosen("c", &["residents"]));
    let now = at(2026, 10, 22, 10, 45);
    sync(&e, house_read(people.clone(), now), now).await;
    let notes = admin_notes(&e);
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert!(
        notes[1].contains("2 people cannot be invited") && notes[1].contains("- c ("),
        "{}",
        notes[1]
    );
    // everyone chose: nothing; a falling back later is news again, with a new key
    let chose: Vec<DirPerson> = ["a", "b", "c"]
        .iter()
        .map(|n| resident(n, &["residents"]))
        .collect();
    let now = at(2026, 10, 22, 11, 0);
    sync(&e, house_read(chose, now), now).await;
    assert_eq!(admin_notes(&e).len(), 2);
    let now = at(2026, 10, 23, 11, 0);
    sync(
        &e,
        house_read(vec![unchosen("a", &["residents"])], now),
        now,
    )
    .await;
    assert_eq!(admin_notes(&e).len(), 3);
}

#[tokio::test]
async fn a_recurring_notice_gets_a_new_key() {
    // like the homeserver, the fake chat drops a key it has seen: each episode is told
    let e = managing(vec![house_with_group()]);
    let mut f = resident("f", &[]);
    f.active = false;
    let g = resident("g", &["residents"]);
    e.chat.members.lock().unwrap().extend([
        in_room("!house:x", "@f:x", false),
        in_room("!house:x", "@g:x", false),
    ]);
    let now = at(2026, 10, 22, 10, 0);
    sync(&e, house_read(vec![f.clone(), g.clone()], now), now).await;
    assert_eq!(admin_notes(&e).len(), 1);
    // active again, then deactivated again another day: told again
    let now = at(2026, 10, 23, 10, 0);
    sync(
        &e,
        house_read(vec![resident("f", &["residents"]), g.clone()], now),
        now,
    )
    .await;
    e.chat
        .members
        .lock()
        .unwrap()
        .push(in_room("!house:x", "@f:x", false));
    let now = at(2026, 10, 24, 10, 0);
    sync(&e, house_read(vec![f, g], now), now).await;
    let notes = admin_notes(&e);
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert!(notes[1].contains("f is deactivated"), "{}", notes[1]);

    // the same hold again after it ended: a new notice
    let e = managing(vec![house_with_group()]);
    let everyone = ["@a:x", "@b:x", "@c:x", "@d:x", "@e:x"];
    let fill = |e: &Engine<FakeWiki, FakeChat>| {
        let mut m = e.chat.members.lock().unwrap();
        m.clear();
        m.extend(everyone.iter().map(|w| in_room("!house:x", w, false)));
    };
    let few = || vec![resident("a", &["residents"])];
    let all = || {
        ["a", "b", "c", "d", "e"]
            .iter()
            .map(|n| resident(n, &["residents"]))
            .collect::<Vec<_>>()
    };
    fill(&e);
    let now = at(2026, 10, 22, 10, 0);
    sync(&e, house_read(few(), now), now).await;
    assert_eq!(admin_notes(&e).len(), 1);
    let now = at(2026, 10, 22, 10, 15);
    sync(&e, house_read(all(), now), now).await;
    assert!(e.state.lock().await.rooms["!house:x"].hold.is_none());
    let now = at(2026, 10, 23, 10, 0);
    sync(&e, house_read(few(), now), now).await;
    let notes = admin_notes(&e);
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert!(notes[1].contains("4 removals held"), "{}", notes[1]);
    assert!(e.chat.removed.lock().unwrap().is_empty());
}
