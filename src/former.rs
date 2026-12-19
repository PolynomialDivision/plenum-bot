//! The texts the bot wrote into its documents in earlier versions. A document that still has
//! one of them is the bot's, not changed by anyone: it gets the bot's newest text. (Outline's
//! "untouched", updatedAt equal to createdAt, is lost with the bot's own first renewal: the
//! templates of 2026-10-22 renewed on 2026-10-23 kept their old text on 2026-11-07.)
//!
//! When a text in `protocol` changes, its old version goes here.

use crate::config::Plenum;

/// A text compared by its letters and digits only: Outline gives a document back in its own
/// Markdown (escapes, list marks, table spacing), the words stay (checked against Outline
/// 1.12.0, 2026-11-07). FNV-1a, stable across Rust versions (it is kept in the state).
pub fn fingerprint(text: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for c in text.chars().filter(|c| c.is_alphanumeric()) {
        for l in c.to_lowercase() {
            let mut b = [0; 4];
            for byte in l.encode_utf8(&mut b).bytes() {
                h ^= u64::from(byte);
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
    }
    h
}

/// The template's former texts (`protocol::DEFAULT_TEMPLATE`).
pub fn templates() -> Vec<String> {
    vec![
        TEMPLATE_2026_10_22.to_owned(),
        TEMPLATE_2026_10_23.to_owned(),
        TEMPLATE_2026_11_08.to_owned(),
    ]
}

/// The chat template document's former texts (`protocol::chat_template_doc_text`).
pub fn chat_templates() -> Vec<String> {
    vec![
        chat_template_doc_2026_11_15(),
        chat_template_doc_2026_12_19(),
    ]
}

/// The example minutes' former texts (`protocol::example_doc_text`).
pub fn examples(plenum: &Plenum) -> Vec<String> {
    vec![
        example_2026_10_23(plenum),
        example_2026_11_08(plenum),
        example_2026_12_19(plenum),
    ]
}

/// 9a98fef to d7075bd
const TEMPLATE_2026_10_22: &str = "\
**{{plenum}}** on {{weekday}}, {{date}} at {{time}}

| Facilitation | Minutes | Present |
|---|---|---|
|  |  |  |

## Agenda

➕ New items from the chat (!top) go here.

## Minutes

A heading (###) for each item, and below it what was discussed.

## Decisions and tasks

A line that starts with \"Decision:\" goes into the list of decisions after the plenum. \
Tasks as a checklist (type \"[]\" at the start of a line in Outline): who does what by when. \
What stays open here is in the next minutes again.

{{open_tasks}}
";

/// f3eed1f to ab826dd (deployed until 2026-11-07)
const TEMPLATE_2026_10_23: &str = "\
**{{plenum}}** on {{weekday}}, {{date}} at {{time}}

| Facilitation | Minutes | Present |
|---|---|---|
|  |  |  |

## Agenda

➕ New items from the chat (!top) go here.

## Minutes

A heading (###) for each item, and below it what was discussed.

## Decisions and tasks

A line that starts with \"Decision:\" goes into the list of decisions after the plenum. \
Tasks as a checklist (type \"[]\" at the start of a line in Outline): who does what by when; \
type \"@\" and pick the person, they are told in the wiki and in the plenum's chat. What \
stays open here is in the next minutes again.

{{open_tasks}}
";

/// With the people row (facilitation, minutes, present), until the one-page minutes
/// (2026-12): people are no part of the template any more.
const TEMPLATE_2026_11_08: &str = "\
**{{plenum}}** · {{weekday}}, {{date}}, {{time}}

➕ The bot writes the result here after the plenum (please leave this line).

| Facilitation | Minutes | Present |
|---|---|---|
|  |  |  |

## Topics

:::info
- **A new topic:** type ### and a space, then its title (or the small heading from the + menu).
- Below it: what it is about; what should come of it (information, a discussion or a decision); your proposal, if you have one.
- Thoughts and questions: as points under the topic, with your name.
- As its last line: Result: (filled in at the plenum; a decision on a line of its own that starts with the word Decision and a colon).
- A topic whose result stays empty comes onto the next page. Not needed any more? Delete it.
- From the chat: !top and your topic.
:::

➕ Topics from the chat are added above this line (please leave it).

## Tasks

A task is a checklist item (type [] and a space): who does what by when; type @ and pick the \
person, Outline shows them a notice. What stays open comes onto the next page.

{{open_tasks}}
";

/// The chat template with the people lines, until the one-page minutes (2026-12).
const CHAT_TEMPLATE_2026_11_15: &str = "\
Minutes {{plenum}} {{date}}
Present:
Facilitation:
Minutes by:

{{topics}}

Decisions:
-

Tasks:
-

Postponed:
-

Done:
{{open_tasks}}";

/// Until de30752 (deployed until 2026-12-19): the template was posted before each meeting.
fn chat_template_doc_2026_12_19() -> String {
    use crate::protocol::{DEFAULT_CHAT_TEMPLATE, MARKERS_HELP};
    format!(
        "The template the bot posts in the room before each meeting (and on `!minutes \
         template`): people copy it, fill it in and post it as the minutes. Below a topic's \
         \"Outcome\" a line each: {MARKERS_HELP}. A template posted back unfilled is not taken. \
         Change the text in the box below as you like (another language, other labels: see \
         docs/CHAT-MINUTES.md of the bot). The lines from the one with {{{{topic}}}} to the next \
         heading are written once for each topic of the open page ({{{{n}}}} is its number); \
         keep {{{{open_tasks}}}} where the open tasks go (topics and tasks for meetings shared \
         in full only).\n\n```\n{DEFAULT_CHAT_TEMPLATE}\n```\n"
    )
}

fn chat_template_doc_2026_11_15() -> String {
    format!(
        "The template the bot posts in the room before each meeting (and on `!minutes \
         template`): people copy it, fill it in and post it as the minutes. Change the text in \
         the box below as you like (another language, other labels: see docs/CHAT-MINUTES.md \
         of the bot); keep {{{{topics}}}} and {{{{open_tasks}}}} where the open page's topics and \
         the open tasks go (for meetings shared in full only).\n\n```\n{CHAT_TEMPLATE_2026_11_15}\n```\n"
    )
}

/// 6c0d0b8 to b320999: with the table of people and "Result:" below each topic.
fn example_2026_11_08(plenum: &Plenum) -> String {
    format!(
        "_An example of finished minutes, to copy from. The real ones are under “{protocols}”; \
         the bot makes them from the template before each meeting._

**{name}** · Sunday, 1 November 2026, 19:00

:::success
**Result of the plenum** (filled in by the bot when the minutes were closed)

- ✅ Decided: we ask the landlord for a second yellow bin.
- ✅ Decided: we buy the compost bin from the house cash box.
- ⏭️ On the next page: Bike cellar (not reached)
- 📌 Tasks: Ben: write to the landlord about the second bin by Friday; Cara: buy the compost bin by next Sunday
:::

| Facilitation | Minutes | Present |
|---|---|---|
| Anna | Ben | Anna, Ben, Cara, Dan |

## Topics

### Bins in the yard

**From:** Ben

The yellow bin is often full by Thursday. A second one would fit next to the door. Goal: a decision.

- Dan: or we flatten the boxes better?

**Result:** A second one is needed all the same.

Decision: we ask the landlord for a second yellow bin.

### Compost bin

**From:** Cara

Cara found one for 40 €. Proposal: we buy it from the house cash box.

**Result:** Everyone agrees, Dan would rather have a bigger one next year.

Decision: we buy the compost bin from the house cash box.

### Bike cellar

**From:** Anna (from the chat)

It is too full; old bikes could go. Goal: a discussion.

**Result:**

## Tasks

- [ ] Ben: write to the landlord about the second bin by Friday
- [ ] Cara: buy the compost bin by next Sunday
- [x] Dan: put up the new cleaning rota

_The result box at the top is what the bot wrote when the minutes were closed. The two lines \
starting with “Decision:” went into the list of decisions. “Bike cellar” has an empty result: \
it came onto the next page by itself. Ben's and Cara's tasks are still open, so they come along \
too; Dan's is ticked off and done._
",
        name = plenum.name,
        protocols = plenum.protocols_title(),
    )
}

/// d7075bd to ab826dd
fn example_2026_10_23(plenum: &Plenum) -> String {
    format!(
        "_An example of finished minutes, to copy from. The real ones are under “{protocols}”; \
         the bot makes them from the template before each meeting._

**{name}** on Sunday, 1 November 2026 at 19:00

| Facilitation | Minutes | Present |
|---|---|---|
| Anna | Ben | Anna, Ben, Cara, Dan |

## Agenda

* Bins in the yard (Ben)
* Compost bin (Cara)

## Minutes

### Bins in the yard

The yellow bin is often full by Thursday. A second one would fit next to the door.

Decision: we ask the landlord for a second yellow bin.

### Compost bin

Cara found one for 40 €. Everyone agrees, Dan would rather have a bigger one next year.

Decision: we buy the compost bin from the house cash box.

## Decisions and tasks

- [ ] Ben: write to the landlord about the second bin by Friday
- [ ] Cara: buy the compost bin by next Sunday
- [x] Dan: put up the new cleaning rota

_After the meeting the two lines starting with “Decision:” go into the list of decisions. Ben's \
and Cara's tasks are still open, so they come along to the next minutes; Dan's is ticked off \
and done._
",
        name = plenum.name,
        protocols = plenum.protocols_title(),
    )
}

/// b320999 to de30752 (deployed until 2026-12-19): the result box with topics and tasks.
fn example_2026_12_19(plenum: &Plenum) -> String {
    format!(
        "_An example of finished minutes, to copy from. The real ones are under “{protocols}”; \
         the bot makes them from the template before each meeting._

**{name}** · Sunday, 1 November 2026, 19:00

:::success
**Result of the plenum** (filled in by the bot when the minutes were closed)

- ✅ Bins in the yard: we ask the landlord for a second yellow bin.
- ✅ Compost bin: we buy the compost bin from the house cash box.
- ⏭️ On the next page: Bike cellar (not reached)
- 📌 Tasks: Ben: write to the landlord about the second bin by Friday; Cara: buy the compost bin by next Sunday
:::

## Topics

### Bins in the yard

**Background**

The yellow bin is often full by Thursday. A second one would fit next to the door. Goal: a decision.

- Dan: or we flatten the boxes better?

**Outcome**

A second one is needed all the same.

✅ Approved: we ask the landlord for a second yellow bin.

➡️ ToDo: Ben: write to the landlord about the second bin by Friday

### Compost bin

**Background**

Cara found one for 40 €. Proposal: we buy it from the house cash box.

**Outcome**

Everyone agrees, Dan would rather have a bigger one next year.

Decision: we buy the compost bin from the house cash box.

- [ ] Cara: buy the compost bin by next Sunday

### Bike cellar

**From:** Anna (from the chat)

**Background**

It is too full; old bikes could go. Goal: a discussion.

**Outcome**

## Tasks

- [x] Dan: put up the new cleaning rota

_The result box at the top is what the bot wrote when the minutes were closed. The lines \
starting with ✅ or with “Decision:” went into the list of decisions (other words work too: \
“Approved:”, “Beschluss:”). “Bike cellar” has nothing below “Outcome”: it came onto the next \
page by itself. Ben's task (a line with ➡️) and Cara's (a checklist item) are still open, so \
they come along too; Dan's is ticked off and done._
",
        name = plenum.name,
        protocols = plenum.protocols_title(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fingerprint_sees_only_the_words() {
        assert_eq!(
            fingerprint("**A** \\[x\\] - Decision: \"yes\"\n\n| a | b |"),
            fingerprint("* a [x]\n* decision yes\n|a|b|")
        );
        assert_ne!(fingerprint("Decision: yes"), fingerprint("Decision: no"));
        assert_eq!(fingerprint("Ä"), fingerprint("ä"));
    }

    #[test]
    fn the_former_texts_are_not_the_current_ones() {
        let p = crate::protocol::tests_plenum();
        let now = fingerprint(crate::protocol::DEFAULT_TEMPLATE);
        assert!(templates().iter().all(|t| fingerprint(t) != now));
        let now = fingerprint(&crate::protocol::example_doc_text(&p));
        assert!(examples(&p).iter().all(|t| fingerprint(t) != now));
        assert!(templates()[1].contains("## Agenda"));
        assert!(templates()[2].contains("| Facilitation | Minutes | Present |"));
        let now = fingerprint(&crate::protocol::chat_template_doc_text());
        assert!(chat_templates().iter().all(|t| fingerprint(t) != now));
        assert!(chat_templates()[0].contains("Minutes by:"));
        assert!(examples(&p)[0].contains("## Agenda"));
    }
}
