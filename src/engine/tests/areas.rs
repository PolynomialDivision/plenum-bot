//! The plenums' areas in the wiki (areas.rs).

use super::*;

#[tokio::test]
async fn a_template_edited_in_the_wiki_is_used() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await; // creates the template (and November's protocol)
    {
        let mut docs = e.wiki.docs.lock().unwrap();
        let (d, _) = docs
            .iter_mut()
            .find(|(d, _)| d.title == "House plenum: Template")
            .unwrap();
        d.text = "Our own template for {{plenum}} on {{iso_date}}\n\n## Agenda\n".into();
        d.untouched = false; // an edit in Outline sets updatedAt
    }
    e.tick(at(2026, 12, 3, 19, 0)).await;
    let dec = e.wiki.by_title("House plenum 2026-12-06").unwrap();
    assert!(
        dec.text
            .starts_with("Our own template for House plenum on 2026-12-06"),
        "{}",
        dec.text
    );
}

/// A document as the old bot left it: its text in Outline's own Markdown, changed since it
/// was made (by the bot's own renewal).
fn as_the_old_bot_left_it(e: &Engine<FakeWiki, FakeChat>, title: &str, text: &str) {
    let mut docs = e.wiki.docs.lock().unwrap();
    let (d, _) = docs
        .iter_mut()
        .find(|(d, del)| d.title == title && !del)
        .unwrap();
    d.text = text.replace("[]", "\\[\\]").replace("\n\n", "\n\n\n");
    d.untouched = false;
}

#[tokio::test]
async fn the_bots_former_template_and_example_get_the_new_texts() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 1, 12, 0)).await; // the area, no page yet
    let p = e.plenums[0].clone();
    as_the_old_bot_left_it(e, "House plenum: Template", &former::templates()[1]);
    as_the_old_bot_left_it(e, "House plenum: Example minutes", &former::examples(&p)[0]);
    // state.json of the old bot: no fingerprints
    e.state
        .lock()
        .await
        .plenums
        .get_mut("house")
        .unwrap()
        .written
        .clear();
    e.tick(at(2026, 10, 1, 13, 1)).await; // the area checked again
    let tpl = e.wiki.by_title("House plenum: Template").unwrap();
    assert_eq!(tpl.text, protocol::DEFAULT_TEMPLATE);
    let eg = e.wiki.by_title("House plenum: Example minutes").unwrap();
    assert_eq!(eg.text, protocol::example_doc_text(&p));
    // the example of the version before this one (its result box had topics and tasks too)
    let last = former::examples(&p).pop().unwrap();
    assert!(last.contains("- 📌 Tasks: Ben"), "{last}");
    as_the_old_bot_left_it(e, "House plenum: Example minutes", &last);
    (e.state.lock().await.plenums.get_mut("house").unwrap())
        .written
        .clear();
    e.tick(at(2026, 10, 1, 14, 2)).await;
    let eg = e.wiki.by_title("House plenum: Example minutes").unwrap();
    assert_eq!(eg.text, protocol::example_doc_text(&p));
    assert!(eg
        .text
        .contains("**Compost bin**\n\n- ✅ we buy the compost bin"));
    // (a plenum without the result box has an example without one)
    let mut plain = p.clone();
    plain.decision_summary = false;
    assert!(!protocol::example_doc_text(&plain).contains(page::BOX_TITLE));
    e.tick(at(2026, 10, 29, 19, 0)).await;
    let nov = e.wiki.by_title("House plenum 2026-11-01").unwrap();
    assert!(nov.text.contains("## Topics"), "{}", nov.text);
}

#[tokio::test]
async fn the_text_the_bot_wrote_last_is_renewed_too() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 1, 12, 0)).await;
    // the bot renewed it once (no longer untouched) with a text that has changed since
    let id = e.wiki.by_title("House plenum: Rules").unwrap().id;
    as_the_old_bot_left_it(
        e,
        "House plenum: Rules",
        "What applies: the bot's text of a version to come",
    );
    e.state
        .lock()
        .await
        .plenums
        .get_mut("house")
        .unwrap()
        .written
        .insert(
            id,
            former::fingerprint("What applies: the bot's text of a version to come"),
        );
    e.tick(at(2026, 10, 1, 13, 1)).await;
    let rules = e.wiki.by_title("House plenum: Rules").unwrap();
    assert_eq!(
        rules.text,
        protocol::rules_doc_text(&protocol::tests_plenum())
    );
    // and a person's change after that stays
    edit_doc(e, "House plenum: Rules", |t| {
        t.push_str("\nQuiet after 22:00.\n")
    });
    let writes = *e.wiki.writes.lock().unwrap();
    e.tick(at(2026, 10, 1, 14, 2)).await;
    assert!(e
        .wiki
        .by_title("House plenum: Rules")
        .unwrap()
        .text
        .contains("Quiet after 22:00."));
    assert_eq!(*e.wiki.writes.lock().unwrap(), writes, "nothing written");
}

#[tokio::test]
async fn a_renewal_the_wiki_refuses_does_not_stop_the_page() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 1, 12, 0)).await;
    as_the_old_bot_left_it(e, "House plenum: Template", &former::templates()[1]);
    *e.wiki.no_replace.lock().unwrap() = true; // archived in the wiki: Outline 403
    e.tick(at(2026, 10, 29, 19, 0)).await;
    let nov = e.wiki.by_title("House plenum 2026-11-01").unwrap();
    assert!(
        nov.text.contains("## Agenda"),
        "the old template: {}",
        nov.text
    );
    *e.wiki.no_replace.lock().unwrap() = false;
    e.tick(at(2026, 10, 29, 20, 1)).await;
    let tpl = e.wiki.by_title("House plenum: Template").unwrap();
    assert_eq!(tpl.text, protocol::DEFAULT_TEMPLATE, "tried again");
}

#[tokio::test]
async fn a_deleted_decision_list_or_collection_comes_back() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await;
    delete_doc(e, "House plenum: Decisions");
    edit_doc(e, "House plenum 2026-11-01", |t| {
        t.push_str("\nDecision: Kompost.\n")
    });
    e.tick(at(2026, 11, 2, 9, 0)).await;
    e.tick(at(2026, 11, 2, 9, 1)).await;
    let list = e
        .wiki
        .by_title("House plenum: Decisions")
        .expect("created again");
    assert!(list.text.contains("Kompost."), "{}", list.text);
    // The collection is looked up again for the next protocol.
    e.wiki.collections.lock().unwrap().clear();
    e.tick(at(2026, 12, 3, 19, 0)).await;
    assert!(e.wiki.by_title("House plenum 2026-12-06").is_some());
}

#[tokio::test]
async fn a_private_collection_is_never_taken_over_by_its_name() {
    let t = setup(vec![finance()]);
    let e = &t.engine;
    e.wiki
        .collections
        .lock()
        .unwrap()
        .push(("col-other".into(), "Finance group".into()));
    e.tick(at(2026, 10, 20, 12, 0)).await;
    let id = e.state.lock().await.plenums["finance"]
        .collection_id
        .clone();
    assert!(id.is_some_and(|id| id != "col-other"));
}

#[tokio::test]
async fn every_plenum_gets_its_area_with_the_access_its_group_needs() {
    let t = setup(vec![
        plenum("house", "House plenum", "!house:x"),
        kitchen(),
        finance(),
    ]);
    let e = &t.engine;
    e.wiki.groups.lock().unwrap().push("kitchen-floor-1".into()); // finance: not yet in the wiki
    e.tick(at(2026, 10, 20, 12, 0)).await;
    for title in [
        "Kitchen plenum 1st floor: Overview",
        "Kitchen plenum 1st floor: Rules",
        "Kitchen plenum 1st floor: Minutes",
        "Kitchen plenum 1st floor: Decisions",
        "Kitchen plenum 1st floor: Template",
        "House plenum: Overview",
    ] {
        assert!(e.wiki.by_title(title).is_some(), "{title}");
    }
    let access = e.wiki.access.lock().unwrap().clone();
    let cols = e.wiki.collections.lock().unwrap().clone();
    let of = |name: &str| {
        let id = &cols.iter().find(|(_, n)| n == name).unwrap().0;
        access.iter().find(|(c, _)| c == id).unwrap().1
    };
    assert_eq!(of("Plena"), Access::House);
    assert_eq!(of("Kitchen 1st floor"), Access::Members);
    assert_eq!(of("Finance group"), Access::Private);
    let grants = e.wiki.grants.lock().unwrap().clone();
    assert_eq!(grants.len(), 1, "{grants:?}");
    assert_eq!(grants[0].1, "kitchen-floor-1");
    // once the wiki has the finance group, it gets it at the next check (an hour later)
    e.wiki.groups.lock().unwrap().push("finance".into());
    e.tick(at(2026, 10, 20, 12, 30)).await;
    assert_eq!(e.wiki.grants.lock().unwrap().len(), 1);
    e.tick(at(2026, 10, 20, 13, 1)).await;
    assert_eq!(e.wiki.grants.lock().unwrap().len(), 2);
    // the overview: the next dates, how to bring in a topic, the links
    let o = e.wiki.by_title("House plenum: Overview").unwrap();
    assert!(
        o.text.contains("Sunday, 1 November 2026 at 19:00"),
        "{}",
        o.text
    );
    assert!(
        o.text
            .contains("[House plenum: Rules](https://wiki.test/doc/house-plenum:-rules)"),
        "{}",
        o.text
    );
    // written only when it changes
    let writes = *e.wiki.writes.lock().unwrap();
    e.tick(at(2026, 10, 20, 13, 2)).await;
    assert_eq!(*e.wiki.writes.lock().unwrap(), writes);
}

#[tokio::test]
async fn an_area_from_before_is_renamed_not_made_again() {
    // The plenum was renamed in the config: another collection name, other titles.
    let t = setup(vec![kitchen()]);
    let e = &t.engine;
    e.wiki
        .collections
        .lock()
        .unwrap()
        .push(("col-de".into(), "Kitchen 1st floor (old)".into()));
    for (id, title) in [
        ("rules-de", "Old rules of kitchen 1"),
        ("decisions-de", "Old decisions of kitchen 1"),
        ("template-de", "Old template of kitchen 1"),
    ] {
        e.wiki
            .create_doc(id, "col-de", None, title, "Old text")
            .await
            .unwrap();
    }
    {
        // the decision list was written in since
        let mut docs = e.wiki.docs.lock().unwrap();
        let (d, _) = docs
            .iter_mut()
            .find(|(d, _)| d.id == "decisions-de")
            .unwrap();
        d.text = "Our own decisions".into();
        d.untouched = false;
    }
    {
        let mut st = e.state.lock().await;
        let ps = st.plenums.entry("kitchen-floor-1".into()).or_default();
        ps.collection_id = Some("col-de".into());
        ps.rules_doc_id = Some("rules-de".into());
        ps.decisions_doc_id = Some("decisions-de".into());
        ps.template_doc_id = Some("template-de".into());
        // checked a moment ago by the bot before the restart: checked again at once
        ps.area_checked = Some(at(2026, 10, 20, 11, 55));
    }
    e.tick(at(2026, 10, 20, 12, 0)).await;
    let cols = e.wiki.collections.lock().unwrap().clone();
    assert_eq!(
        cols,
        vec![("col-de".to_owned(), "Kitchen 1st floor".to_owned())]
    );
    let rules = e.wiki.by_title("Kitchen plenum 1st floor: Rules").unwrap();
    assert_eq!(rules.id, "rules-de");
    assert_eq!(rules.text, protocol::rules_doc_text(&kitchen()));
    let template = e
        .wiki
        .by_title("Kitchen plenum 1st floor: Template")
        .unwrap();
    assert_eq!(template.id, "template-de");
    assert_eq!(template.text, protocol::DEFAULT_TEMPLATE);
    let decisions = e
        .wiki
        .by_title("Kitchen plenum 1st floor: Decisions")
        .unwrap();
    assert_eq!(decisions.id, "decisions-de");
    assert_eq!(decisions.text, "Our own decisions");
    assert!(e.wiki.by_title("Old rules of kitchen 1").is_none());
}

#[tokio::test]
async fn protocols_are_filed_under_the_minutes() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 29, 19, 0)).await; // prepares the 1.11.
    let protocols = e.wiki.by_title("House plenum: Minutes").unwrap();
    let new = e.wiki.by_title("House plenum 2026-11-01").unwrap();
    assert_eq!(new.parent_id.as_deref(), Some(protocols.id.as_str()));
}

#[tokio::test]
async fn every_area_has_an_example_and_untouched_pages_get_the_newest_text() {
    let t = setup(vec![plenum("house", "House plenum", "!house:x")]);
    let e = &t.engine;
    e.tick(at(2026, 10, 20, 12, 0)).await;
    let example = e
        .wiki
        .by_title("House plenum: Example minutes")
        .expect("the example");
    assert_eq!(example.text, protocol::example_doc_text(&e.plenums[0]));
    // the example is linked from the overview, its decisions count nowhere
    let o = e.wiki.by_title("House plenum: Overview").unwrap();
    assert!(
        o.text
            .contains("How finished minutes look: [House plenum: Example minutes]"),
        "{}",
        o.text
    );
    assert!(e.state.lock().await.plenums["house"].decisions.is_empty());
    // an untouched page of the bot's with an older text: renewed at the next check
    {
        let mut docs = e.wiki.docs.lock().unwrap();
        let (d, _) = docs
            .iter_mut()
            .find(|(d, _)| d.title == "House plenum: Minutes")
            .unwrap();
        d.text = "an older text".into();
    }
    // ... one someone wrote in: left alone
    edit_doc(e, "House plenum: Rules", |t| t.push_str("\nOur rule."));
    e.tick(at(2026, 10, 20, 13, 1)).await;
    let minutes = e.wiki.by_title("House plenum: Minutes").unwrap();
    assert_eq!(minutes.text, protocol::protocols_doc_text(&e.plenums[0]));
    assert!(e
        .wiki
        .by_title("House plenum: Rules")
        .unwrap()
        .text
        .ends_with("Our rule."));
}
