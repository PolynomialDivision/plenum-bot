# Handoff: one-page minutes (for an independent review by Opus)

Written 2026-12-03 by Claude Fable 5.2. Branch `one-page-minutes` (from `main` at `b320999`,
which is what runs in production). **Nothing is committed, nothing is deployed.** All changes
are in the working tree of `plenum-bot`.

This file is the brief. Section 1 is the task for the reviewer; the rest is what the reviewer
needs to do it without trusting the author.

Read §12 and §13 first if you come to this after 2026-12-03 (§13 is the second review of
§12's changes and corrects some of its claims): the review of §11 was followed by five
decisions of the owner that changed what §2–10 say about the section's end (a rule then, a
marker line now), withdrawn minutes, archived or deleted pages, the message of wiki-origin
minutes after the close, and PDFs. §2–10 are left as they were written, as the record of what
was reviewed; where they differ from §12, §12 and the code are right.

## 1. Task for the reviewer

You are asked for an independent, deep review and an improvement round of this change. Do
**not** accept the design or the code because this file argues for them. The author had one
view of the problem and may be wrong about the architecture, about Outline, or about what the
tests prove. Specifically:

1. Read the requirements (section 2) and form your own view of the simplest design that meets
   them **before** reading sections 4 to 8. Then compare. If you would have chosen otherwise,
   say so and why, even if you do not change it.
2. Try to break the invariants of docs/adr/0001-one-page-minutes.md. For each, find the test
   that claims to prove it and decide whether it does. Write the missing tests. A test that
   fails is a result, not a nuisance: fix the code, not the test.
3. Review `src/merge.rs` and `sync_section` in `src/engine/chat_flow.rs` line by line. They are
   the core, they are new, and they were reviewed only by their author.
4. Review `src/record.rs` and `src/html.rs` line by line. They were written by the *aborted
   earlier attempt* (another model), kept because their tests are good, and **not** reviewed
   in depth by the author of this file (section 3).
5. Look for what can be removed. Section 9 lists the author's own suspicions.
6. Fix what you find, add tests, keep `tools/bots/bot-local.sh plenum-bot all one-page` green
   (tests, clippy `-D warnings`, fmt), and report: what you checked, what you found, what you
   changed, what you would not ship and why.

Hard rules (from the owner; they bind the reviewer too): no deployment, no `make deploy`, no
`docker` against the host, no writes to production data, no reading of bot stores, the Matrix
database or secrets, no commit or push unless the owner asks. The migration must stay a dry run
by default and never delete.

How to run: from the `house-infra` checkout,
`tools/bots/bot-local.sh plenum-bot test one-page [-- <one filter>]` (add `-- --nocapture`
after the filter for output), `tools/bots/bot-local.sh plenum-bot all one-page` for tests,
clippy and the format check. `cargo fmt` inside `plenum-bot`.

## 2. Requirements (the owner's, condensed)

- Reliable sync between Matrix and Outline in both directions as far as each platform allows.
- One logical record per plenum, exactly one visible Outline document; no extra original,
  import or generated documents.
- The same presentation whichever way the minutes came.
- Edits in Matrix handled reliably; no duplicate publications in the room; never two
  near-identical minutes in the room.
- No attendance, no author fields; few mandatory fields; a simple, flexible, mobile-friendly
  template; an unfilled template is not imported.
- An overview at the top of the page (decided, rejected, deferred, compromises, tasks with
  owners, information, open questions, next agenda), regenerable without overwriting manual
  content, never re-imported as input.
- A discreet, correct notice that and when the minutes were published in Matrix, with a link;
  shown only if published; never claiming Matrix is current when it is not.
- Full content preservation; robust to differently formatted and incomplete minutes; no
  invented decisions or tasks; no silent data loss.
- Safe concurrent edits (no blind last-write-wins); recovery after failures and restarts;
  duplicate, late and out-of-order events; partial API success; deleted or moved documents;
  redactions; manual changes to generated sections; historical records; existing duplicates.
- Carrying the full content over is to be separate from optional structural extraction.
- Migration with a dry run; nothing irreversible; no merging or deleting by title or date.
- Regression fixture: an `m.replace` event of minutes with the cases the task named (one of
  several things approved and the others deferred; a purchase deferred and an interim solution
  approved; a supporter wanted and no owner; a nested topic; the next agenda). Its content is
  invented: no real minutes, names, rooms or events are in the repository.

## 3. The aborted earlier attempt, and what became of it

The task was first started with another model (Opus 5.5) and interrupted. The working tree was
clean before that, so every uncommitted change is that attempt's or this one's; none is the
owner's.

| Part of the earlier attempt | Verdict | Why |
|---|---|---|
| Section in the meeting's page instead of a child document; day page with a pre-chosen ID | adopted | it is the root-cause fix and the simplest storage |
| `record.rs` (Markdown-AST reader, markers, DE/EN labels), `html.rs` (HTML fallback), fixtures | adopted, **not deeply reviewed** | good tests incl. the full-minutes fixture; one bug fixed (an open checkbox under "Done:" counted as content) |
| Result box "at a glance" (`page::Glance`, `result_box_full`), no people row, new templates | adopted | meets the overview and template requirements |
| `!minutes migrate [apply]` | adopted, reworked | now reconciles by content after a crash, tells legacy threads once |
| "Adopted forever": a section changed in the wiki is given up at the first touch (`section`, `misses`, `sent`, `trying`, `write_section`, `section_written`, `adopt`, `take_section_off`) | **discarded, replaced** | it ends the sync exactly when two people work on the minutes; replaced by the line merge |
| Reading the section alone with the wiki reader once changed | **discarded, replaced** | a property test showed 36 % of random minutes read differently from their message that way (Outline's Markdown has no empty lines) |
| Two-line italic publication note, time = time of the note | replaced | one notice form for both directions, the send time stored |
| Tests that set state by hand to simulate a crash | replaced where found | they did not mirror what the code saves; now real lost-answer flows |

## 4. Root causes

1. Two documents: by design (`write_copy`, `copy_place` in `b320999`), not by a race.
2. Edits looked unreliable because the first wiki-side touch froze the copy silently until the
   next message edit.
3. Reading depended on which side the text came from.

## 5. Architecture (short; the reasoning is in docs/adr/0001-one-page-minutes.md)

Outline is the store. A Matrix message is carried, line for line, into one delimited section of
the meeting's page. Both sides may change that section; the bot merges by lines and writes only
by compare-and-swap of text it just read. Reading for decisions and tasks is a separate step.

```
Matrix message(s) ──to_wiki──► section body (lines) ──merge(pairs, new, wiki now)──► CAS patch
        ▲                                                         │
        │ reply (edited in place; a new reply only on conflict)   ▼
   thread status  ◄── ahead / skipped / released ◄── page read (tick, poll, close)
                                                              │
        lists, result box ◄── record::parse(message with the wiki's changed lines)
```

Alternatives considered and rejected: an internal canonical model with projections; semantic
merging of topics; whole-document rewrites; giving a section up at the first wiki change.

## 6. Data model

`state::Filing` (store/minutes.json), per meeting or day:

- `messages: Vec<Taken>`: event ID, thread, sender, `text`, `text_at` (an older edit never
  replaces a newer one), withdrawal, reaction and receipt steps.
- `page`, `day_page`, `doc_id`: the page the section is on; a day page's ID, chosen first.
- `pairs: Vec<merge::Pair>`: `{chat, wiki}` per line of the message as last carried over.
- `writing: Option<Writing>`: the write under way, saved before it.
- `created`, `notice`, `ahead`, `skipped`, `unwritten`, `left`, `seen`, `checked_at`, `misses`.
- `adopted` (+ `adopted_due`, `adopted_told`): the section is the page's own text now.
- `read`, `applied`, `listed`, `applied_link`: what was read and what reached the lists.
- Legacy: `written`, `old_copy`, and `created && page.is_none()` = a copy document from before.

`state::Close` gained `published`, `published_at`, `published_summary`, `published_noted`,
`box_written`.

Fields of the old format that no longer exist (`sent`, `trying`, …) are ignored on load (no
`deny_unknown_fields`); new fields default. No state migration step is needed.

## 7. Implementation map

| File | What |
|---|---|
| `src/merge.rs` (new) | `Pair`, `merge(pairs, new, wiki) -> Merged`, `Merged::{pairs, is}`, `held`, `carried`, `stamp`, `key`; 13 tests incl. a 400-seed property test |
| `src/engine/chat_flow.rs` | `sync_section`, `withdraw_section`, `release`, `check_sections`, `section_reading`, `section_page`, `make_day_page`, `insert_section`, `migrate`, `migrate_one`, `answer_messages`, `file`, `apply` |
| `src/engine/close.rs` | reads the section as the wiki has it; `refresh_box`, `chat_record`, `note_publication` |
| `src/minutes.rs` | `section_notice`, `section_body`, `page_lines`, `with_wiki_changes`, `not_carried`, `receipt`, `to_wiki` |
| `src/page.rs` | `SECTION_MARK`, `Section`, `chat_section`, `section`, `box_range`, `Glance`, `result_box_full` |
| `src/record.rs`, `src/record/tests.rs`, `src/record/fixtures/` | the reader (earlier attempt) |
| `src/html.rs` | HTML to Markdown for messages whose structure is only in `formatted_body` (earlier attempt) |
| `src/protocol.rs`, `src/former.rs` | templates without people, `publication_note`, older templates recognised |
| `src/state.rs` | the model above |
| `src/engine/fakes.rs` | `race`, `lose_create`, `patch` honouring `lose_answer`/`lose_read_back` |
| `src/outline.rs` | `archive`; the ignored integration test rewritten for sections and merging |
| `docs/CHAT-MINUTES.md`, `docs/PLENUM-PAGES.md` §13, `README.md`, `docs/adr/0001-…` | documentation |

Parsing strategy: pulldown-cmark over the text, then lines classified as topic, label, item or
text; deterministic; only marked lines become items; German and English labels with one typo
forgiven; emoji with or without variation selector; nested topics; several outcomes per topic.

UX: 📥 at once; one reply per message, edited in place for status; a new reply only when a
person must act (lines not carried over; minutes that left the wiki; a legacy copy). One short
plain-text template, auto-posted once after the reminder and on `!minutes template`.

## 8. Tests

`tools/bots/bot-local.sh plenum-bot all one-page`: **435 passed, 0 failed, 8 ignored**; clippy
with `-D warnings` clean; `cargo fmt --check` clean. Baseline on `main` was 379 passed, 8
ignored.

The 8 ignored tests need real services. One of them matters here and **has not been run**:
`chat_minutes_in_a_real_outline` (`OUTLINE_IT_URL`, `OUTLINE_IT_KEY`). No test in this change
ran against a real Outline or a real homeserver.

The real event the task spoke of was not attached to it. The fixture
(`src/record/fixtures/plenum-full.md`, `.edit.json`) has the cases the task described, with
invented topics, people, date and IDs (checked again on 2026-12-03, when the topics that had
followed the task's description were replaced too). It is not the original event.

## 9. Known weaknesses, limits and open questions (the author's own list)

1. **Outline's behaviour is assumed, not measured**: that `findText` matches a multi-block
   text taken from `documents.info`; how it serialises `:::info` notices, `\` paragraphs and
   the `$` and `!` in matrix.to links; that the read-back has one line per line written. If
   line counts differ, `Merged::pairs` falls back to matching by words and unmatched lines
   count as not the bot's, which makes a section "ahead" without anyone having touched it.
2. `merge::key` ignores ASCII punctuation, so a formatting-only change by a person is not
   protected. Exact comparison would be safer for people and fragile against Outline's
   rewriting. This trade-off deserves a second opinion.
3. Hunks of equal size are split line by line by position. If a message both removes and adds
   the same number of unrelated lines, they are paired wrongly; the result is still safe (each
   is replace-if-untouched) but a skipped change may name the wrong line.
4. `with_wiki_changes` returns None when the pairs are not of the current messages or the line
   counts differ (an unclosed code fence is closed on the page); the fallback reads the section
   alone, with the 36 % caveat of section 3.
5. A withdrawn message whose section was changed in the wiki keeps its whole text on the page
   (under a notice). That keeps people's work together and keeps text the sender deleted in
   Matrix. The opposite choice (remove the bot's untouched lines, leave a torso) was rejected;
   it is a product decision the owner may see differently (the owner did: §12.2). (Review: that text is no longer
   read for decisions or tasks, `page::withdrawn_section`; before, the close read it as the
   page's own and brought back what the thread had said was taken out.)
6. `release` when the page has a chat section the bot has no record of: nothing is written and
   the thread is told. Reachable after a state restore from backup. Not tested end to end.
7. The close marks a filing `adopted` when its section is gone, without a reply of its own
   (the receipt says so at the next change).
8. The room message of wiki-origin minutes is not updated after the close. The bot could edit
   its own message; that would also need the lists to follow page edits after the
   close, which the bot has never done. Left as a documented limit and an open decision. (Done since: §12.4.)
9. Polling: one `documents.info` per watched filing every 15 minutes for 30 days. Fine for a
   house; not measured.
10. The receipt lists what the *message* says, not what the page says, also when the page is
    ahead (it says the page is the current text).
11. Rollback: `b320999` should ignore the new fields and stop following sections written by
    this version (it looks for a copy document that is not there). Reasoned, not tested.
12. Suspected removable: `Filing::noted_on_page` (review: keep it; `b320999` after a rollback
    would append a link line to the page for a filing without it, so it is now set by `apply`
    too), parts of `former.rs` only needed for
    templates of the earlier attempt that never shipped; `page::result_box`/`result_box_with`
    exist for tests only.
13. `src/engine/chat_flow.rs` is about 2100 lines; `sync_section` is long. Splitting it was not done.

## 10. Migration, deployment, rollback

- Existing duplicates (copy documents) are **not** changed by upgrading. `!minutes migrate` in
  an admin's direct chat lists what it would do; `!minutes migrate apply` moves only copies the
  bot alone wrote and archives them (restorable in Outline). Changed copies are named with
  their links for a person to merge by hand. It can be run again at any time.
- Before a deployment: run `chat_minutes_in_a_real_outline` against a test Outline of the
  deployed version; take a copy of `store/state.json` and `store/minutes.json`; update
  `house-infra/docs/BOTS.md` (the "Minutes from the chat" paragraph) and
  `house-infra/docs/PLENUM.md` (around "Chat minutes"), which still describe the copy document
  on purpose, because that is what runs.
- The default page and chat templates change. A template in the wiki that the bot made and
  nobody edited follows the new default at the next tick; an edited one stays. That is a
  visible change in production on first start and the only automatic write to existing wiki
  documents.
- Rollback: redeploy the previous image; see 9.11.

## 11. Independent review (2026-12-03): what changed, what is left

State after the review: `tools/bots/bot-local.sh plenum-bot all one-page` green, 476 passed,
8 ignored (the counts in §8 are those before it). Fixed, each with a test that failed first:

- `sync_section`: a withdrawal whose removal landed but whose answer was lost (or the page
  gone meanwhile) released the filing for good; the same message taken again never reached
  the page. Now finished from what the page shows (`off_the_page`).
- `page::chat_section`: a section whose rule a person deleted ran on to the next rule (the
  PDF link adds one, on pages closed before 2026-12-03) and swallowed the topics; rules
  inside code blocks ended it. Now fence-aware and stops at the page's own markers (a notice
  title only after its `:::`).
- `minutes::page_lines`: a rule inside a code block was dropped; `message_body` took a quote
  after the title for a reply fallback and dropped it (`to_wiki` no longer strips again).
- Withdrawn text left on a page was read as the page's decisions at the close
  (`page::withdrawn_section`, skipped by `without_chat_section`); an empty paragraph of
  Outline's alone no longer keeps a withdrawn section on the page.
- `merge::key` keeps separators between digits ("1,5" vs "15"); `merge::matches` trims the
  common start and end and caps the table (a 64 KB message of short lines took gigabytes);
  `message_body` was quadratic; the "not carried" reply quotes at most 40 lines (its text also
  had runs of spaces).
- `migrate_one`: a filing whose page took no section reported "still being written" forever.
- `noted_on_page` kept and set by `apply` too (rollback, 9.12).
- After the review, by the owner's decision of 2026-12-03: PDFs were removed, the bot makes
  none (docs/PLENUM-PAGES.md §14; 478 passed, 8 ignored after it).
- `record.rs`, `html.rs`: a panic on `&` before multi-byte text (abort in release), an
  overflow, words silently lost by the HTML conversion (10 % rule), cubic time on deep lists,
  hidden text in attributes becoming marked lines, the typo rule inventing tasks and decisions
  ("Ausgabe:", "Reinigung:"), "Nächstes Plenum: Sonntag 19 Uhr" read as a postponed topic,
  the bot's own ☑ read as a decision, `→` as a task marker; see the tests in
  `src/record/tests.rs` and `src/html.rs`.

Left for the owner: whether a redacted message's untouched lines should stay on the page
(9.5; decided since, §12); task de-duplication across topics and whether quoted lines (`>`) are read; minutes
filed by their day because the meeting's page could not be made (wiki down) get a page beside
it (ADR invariant 1). Before a deployment, against a real Outline: `chat_minutes_in_a_real_outline`
(it now also has a quote, a table, numbers and an emoji marker).

## 12. After the review: the owner's decisions of 2026-12-03 (not reviewed by a second model)

The review left four questions to the owner. All were decided and implemented by the author of
§1–10, with tests; nobody else has read this code yet. State after it:
`tools/bots/bot-local.sh plenum-bot all one-page` green, 488 passed, 8 ignored.

1. **The section's end** is a line only the bot writes (`page::SECTION_END`,
   "⬆️ End of the minutes from Matrix (please leave this line)."), not a rule. A rule people put
   into a section no longer ends it; a message line that reads like the end line is written as
   code (`minutes::to_wiki`). Rules in messages are still not carried (`page_lines` says why).
   Tests: `a_rule_people_put_into_the_section_in_the_wiki_does_not_end_it`,
   `a_message_with_the_sections_end_line_in_it_cannot_end_the_section`,
   `a_section_without_its_end_line_never_swallows_the_pages_topics`.
2. **Withdrawn minutes** leave only the lines people changed or added, under
   `WITHDRAWN_NOTICE` (`withdraw_section` writes `merged.text`, not the section's body). 9.5 is
   answered by this. Tests: `the_lines_people_wrote_in_a_section_stay_when_its_message_is_deleted`,
   `minutes_withdrawn_but_left_on_the_page_are_not_read_as_its_decisions`.
3. **An archived or deleted page is waited for** (`Filing::away`, `chat_flow::away`,
   `check_sections`): no release, one reply (`AWAY`), followed again when the page is back.
   `release` is left for a section people dissolved or one the bot did not write. The close
   reads the messages while a filing is away. Tests:
   `a_page_archived_in_the_wiki_is_left_alone_and_followed_again_when_it_is_back`,
   `a_page_deleted_and_restored_and_a_section_duplicated_by_a_person`.
4. **The closed page stays the minutes** (`src/engine/follow.rs`, docs/CHAT-MINUTES.md §8,
   ADR decision 11): the decision list, the open tasks, the result box and the bot's own
   message follow a closed page for 30 days. `apply`'s list part became `lists_follow`, shared
   by both; it now takes the new decisions out before it adds them, so a second run after a
   failed step adds none twice. Tests: `src/engine/chat_flow/tests/follow.rs` (10).
5. **No PDFs** (docs/PLENUM-PAGES.md §14): removed with their crates. `[pdf]` in a config is
   accepted and ignored (production runs with `MXBOT_STRICT_CONFIG=1`, which a test covers);
   the seven `Close::pdf_*` fields are kept in the state untouched, because `b320999` after a
   rollback would attach and post a second PDF for a close it had begun.

Where I would look first:

- `follow.rs` is new and unreviewed. Its claims: no loop (what is compared is what the page
  gives, not its text); nothing twice after a failure (the block's time and the edit's
  transaction come from `Followed::differs`, saved before); nothing changed on a guess for
  pages closed by an older version. What it leans on and no test here can show: Outline gives
  the same Markdown for the same content at every read (else `says` flips and the room's
  message is edited without a change by people); the note's line is found by `findText` as read.
- A task ticked on an old closed page leaves the plenum's open tasks even when a newer closed
  page still shows it open (`lists_follow`, the same as for chat minutes). Deliberate, arguable.
- `apply` (chat minutes after a close) still dates its decision-list block with the time of
  the write; a crash between the append and the save, retried a minute later, appends a second
  block. `follow.rs` avoids that with a saved time; `apply` could do the same.
- A homeserver that refuses the edit for good makes the tick report a room failure every 15
  minutes for 30 days. There is no giving up, on purpose (an outage must not lose the edit).
- Deployment: `Cargo.lock` has to be pruned of the PDF crates and committed with `Cargo.toml`
  (`tools/bots/bot-local.sh` puts the lock back after every run, so the working tree may show
  it unpruned: `cargo metadata --offline --format-version 1 >/dev/null` in the bot's directory
  prunes it; the image builds with `--locked`). `house-infra`: the config template says
  `[pdf] enabled = false, post_to_room = false` (so `b320999` makes none either);
  `tools/bots/deny.toml` still ignores the PDF crates' advisories and `stacks/outline`'s
  `PLENUM_BOT_SCOPE` still grants `attachments.*`, both to be cut when no rollback to an image
  with PDFs is planned.
- `chat_minutes_in_a_real_outline` now also puts a rule into a section, mirrors the new
  withdrawal and patches the publication note's line. It compiles and has never run.

## 13. Second review (2026-12-03, of §12 only)

An independent review of what §12 changed (`follow.rs`, `lists_follow`, `away`,
`withdraw_section`, the section's end line, the PDF removal, their tests and docs). State after
it: `tools/bots/bot-local.sh plenum-bot all one-page` green, 496 passed, 8 ignored; clippy and
fmt clean. Fixed, each with a test that failed before the fix:

1. **A room message edited although nobody changed the page** (`follow.rs`). What was compared
   (`says`) held the message as the bot would write it *now*, which depends on more than the
   page: `from_chat` (switched off, every minutes message of the last 30 days became a
   summary an hour later), the plenum's name, `withheld_tasks` grown by later meetings, and the
   bot's own way of writing the message (a new version with another layout would have edited
   every message of the last 30 days, and the page notes would have said "updated"). `says`
   is now the page's decisions, open tasks and topics (what the message and the box are
   written from); the message is still written as the bot writes it then, once people did
   change the page. Test: `a_change_of_the_settings_alone_edits_no_message_of_the_past`
   (`a_later_meeting_kept_from_the_chat_does_not_edit_the_message_of_a_page_nobody_changed`
   passes either way: a carried task's "(since …)" keeps it out of `may_share_task`'s match).
   A side effect: the box now also follows a change of the topics alone.
2. **A task ticked on a closed page stayed open once the next meeting had closed**
   (`lists_follow`). That close sets the open tasks anew from its own page, where the task
   reads "… (since 15 Nov 2026)"; `lists_follow` removed `resolved` tasks only by exact text.
   It now closes an open task loosely equal (`same_task`) to a resolved one. Only `follow.rs`
   passes `resolved`; `apply` is unchanged. Test:
   `a_task_ticked_on_the_closed_page_after_the_next_close_is_open_no_more`.
3. **Withdrawn while the page was archived or deleted** (`sync_section`, `check_sections`).
   The bot forgot the section (`off_the_page`): restored, the page showed the withdrawn
   message under "📥 Posted in Matrix" for good, and the same message taken again was released
   at once as "a chat section the bot did not write". Now such a filing is `away` like any
   other (also with no message left, which `check_sections` now looks at), and the withdrawal
   is carried out when the page is back. A day's page gone with no message left is still
   finished at once (it is the bot's own removal whose answer was lost). Test:
   `minutes_withdrawn_while_their_page_is_archived_come_off_it_when_it_is_back`.
4. **An edit while the page was away did not count for the lists when the section was ahead**
   (`away`). `file` keeps `read` while the page is ahead, so the edit the thread was told
   "still counts for the plenum's lists" (`AWAY`) counted neither then nor at the close. With a
   message change the page cannot take, `read` is now the messages' (read with the page's
   changes again once it is back). Test:
   `an_edit_while_the_page_is_archived_counts_for_the_lists_also_when_the_page_was_ahead`.
5. **Minutes pasted from a page could not be a section** (`page_lines`). A message line with a
   page's marker ("➕ The bot writes the result here …", the topics' marker, the PDF's line)
   made `chat_section` stop there: the filing was released right after its first write and the
   thread told the section was "dissolved there". Wrapping such a line as code (as for the end
   line) would not do: the marker's text would still be found by the patches at the page's own
   marker (`insert_section`, the close's box, `add_block`), which replace the first occurrence.
   Those lines are now not carried (`page::is_page_marker`, used by `ends_any_section` too),
   like rules; ADR invariant 2 says so. Test:
   `minutes_pasted_from_a_page_with_its_marker_lines_stay_a_section`.

Also changed:

- `follow.rs`, the branch for pages closed by an older version: it computed a room message
  stamp for a state no older version leaves (`published` set, `published_text` not); removed.
  Its test set that state by hand and so proved that dead branch (it asserted a room edit an
  older version's close can never get). It now builds the close as `b320999` saved it (only the
  fields it had) and asserts that the lists follow, the message and the box are left alone.
- New test `a_restart_after_the_decision_lists_block_writes_nothing_twice` (passes; it checks
  the claim that a block appended before a crash is found again and the room is edited once).
- `chat_minutes_in_a_real_outline` (still never run) now also asserts that the bot's write of
  the note changes nothing the page gives (`topics`, `extract`, `without_box`), that a page
  read twice reads the same (what `says` leans on) and that an archived page is read as such.
- Docs: CHAT-MINUTES.md §2 (marker lines, withdrawal while away, the 30-day limit of waiting,
  one of several messages withdrawn), §8 (what is compared), §11 (the table still said an
  archived or deleted page is given up); PLENUM-PAGES.md §14, §15; the ADR (decisions 11, 13,
  14, invariant 2, a closing section).

Checked and found sound (reasoned, not all by a test): `follow.rs` cannot loop through its own
writes (box, notes, chat section and withdrawn text are all outside what it reads); each save
in `follow_page` leaves a state the next check finishes from (the block by its saved time,
`lists_follow` idempotent since it takes the new decisions out first, the edit by a
transaction from the saved time); the close's baseline matches what the close's last tick
applied, also over several ticks (each tick sets the lists anew) and with chat minutes on the
page or `publication` not full (`hidden` = the page's tasks the close did not take as open);
`apply` behaves as on `b320999` apart from the new decisions taken out first (no doubles after
a retry) and the copy's link line, which is gone with the copy; `is_section_end` cannot be
written by a message (backticks defeat it), and `chat_section` and `withdrawn_section` stop at
each other's notices, so they never claim the same lines; the PDF removal left nothing half
done (`[pdf]` taken as a value and warned about, `Close::pdf_*` round-tripped, `PDF_LINE` still
ends a section).

Left open (for the owner, or for a test against the real services):

- (Closed since, §14.) **One of several messages withdrawn** (decision 13): the bot's untouched lines of it come
  off, but lines people changed or added stay unmarked in the live section and *are read* (seen
  in a scratch run: a decision Ben reworded in the wiki still counts after its sender withdrew
  the message, and nothing tells the thread). The docs said it was "the same" as a whole
  withdrawal; they now say what happens. Marking part of a section would need a region per
  message; the owner's call.
- **Waiting for an away page ends after 30 days** after the minutes' last change
  (`SECTION_WATCH`): a page restored later is seen at the next edit of a message only, while
  the receipt said "When the page is restored, I carry them in"; both texts say "within
  30 days" now.
- `says` still changes with a new version that *reads* a page differently (`protocol::extract`,
  `page::topics`); then the lists and the message follow that reading within 30 days. Only a
  different way of *writing* the message is excluded now.
- A close that ran over several ticks appends its decision-list block from the page as read at
  that tick; a change of the decisions between then and the last tick is in the overview but
  gets no block of its own (the baseline is the last tick's).
- (Closed since, §14.) A follow that turns the minutes message into a summary (the page grew past 16 000 characters)
  or back leaves `wiki_message` and the pin as they were.
- (Closed since, §14.) Pages closed by an older version start from how they read at the first check: a decision
  changed on such a page before that stays in the overview beside the new one (`lists_follow`
  removes only what it knows).
- Late chat minutes on a page whose own message went into the room at its close: if people
  dissolve their section, its decisions become the page's and the bot's room message gets them
  (no second copy of the minutes, but their decisions twice in the room). Reasoned, not tested.
- (Closed since, §14.) `apply`'s decision-list block is still dated with the time of the write (§12): a crash
  between the append and the save, retried a minute later, appends a second block.

Not to ship before: `chat_minutes_in_a_real_outline` passes against the deployed Outline (the
whole of `follow.rs` leans on two reads of an unchanged page giving the same Markdown, and on
`findText` finding the note's line as read); an edit with a reused transaction ID against the
real homeserver is dropped as a resend (`follow.rs` step 4 relies on it after a crash between
the edit and its save, as `answer_messages` does already).

## 14. Third round (2026-12-03): four of §13's open points closed, and no real minutes in the repository

By the author of §12, on the owner's word; not read by a second model. State after it:
`tools/bots/bot-local.sh plenum-bot all one-page` green, 499 passed, 8 ignored.

Closed, each with a test that fails without the change:

- **One of several messages withdrawn** (§13, first point). No region per message was needed:
  the pairs already say where each message's part is (its "Posted …" line names the event).
  `minutes::cut_withdrawn` takes the withdrawn part out of the pairs and out of the section's
  text before the merge, which then goes on with the messages that are left; the part's lines
  people changed or added are written under `WITHDRAWN_NOTICE` after the section, in the same
  compare-and-swap write. `Filing::left_of` names the messages whose thread says so. Tests:
  `several_messages_and_the_wiki_each_change_their_own_lines` (its end was the old behaviour
  and is rewritten), `one_of_several_messages_withdrawn_takes_its_untouched_part_away_whole`.
  Left: a part none of whose lines is found on the page any more is not cut (nothing to tell
  it by); lines people added above the first part's "Posted …" line stay in the section.
- **The pin** follows a message that a follow turned into the summary or back
  (`follow.rs`, after step 4). Test:
  `the_pin_follows_a_message_that_becomes_the_summary_and_the_minutes_again`.
- **Pages closed by an older version**: when the lists follow a page, the overview's decisions
  of that page are set to what the page and its chat minutes say now, as a close sets them, so
  a decision from before the first check does not stay beside the new one. Test:
  `a_page_closed_by_a_version_before_is_followed_from_how_it_reads_at_the_first_check` (it
  now asserts the overview has the one decision).
- **`apply`'s decision-list block**: its heading and decisions are saved before the append
  (`Filing::listing`); the next try finds a block that landed by that heading, whatever the
  time. Test: `a_block_for_the_decision_list_whose_answer_was_lost_is_not_appended_again`
  (the wiki fake got `lose_append`).

Still open from §13: the 30 days of waiting for an away page; a new version that reads pages
differently; a close over several ticks; late chat minutes dissolved on a page whose own
message is in the room. `chat_minutes_in_a_real_outline` does not exercise the partial
withdrawal's write (a section and a withdrawn region in one patch); it should, before a
deployment.

**No real minutes.** The fixtures of `src/record/fixtures/` had invented people and IDs, but
their topics followed the task's description of a real meeting, and the docs named its date.
Topics, date and file names were replaced by invented ones with the same structure
(`plenum-full.md`, `plenum-full.edit.json`); the working tree was searched for account IDs,
room IDs, domains, mail addresses, local paths and names (only `example.org`, `wiki.test`,
`!house:example.org` and the invented Anna, Ben, Cara, Dan, Emil, Eve are in it).

## 15. Attendance and author lines of a message stay off the page (2026-12-03)

The owner's word after seeing a section with "Anwesend: …" in it. `minutes::page_lines`
leaves out what `record::people_lines` takes: a line under a label of `record::PEOPLE`
(attendance, facilitation, minute-taker; exact labels, no typo guessed at), and under such a
label standing alone the list right below it or one plain line. Not read by a second model.
Tests: `who_was_there_and_who_wrote_is_told_from_the_minutes`,
`a_label_of_people_alone_takes_only_the_names_below_it`,
`who_was_there_and_who_wrote_is_on_no_page`; `the_section_says_when_the_minutes_were_posted_and_links_them`
asserted the old behaviour and is changed. 502 passed, 8 ignored.

To judge: this is the one place where the bot leaves out words a person wrote without telling
the thread. "Moderation: Anna" meant as a result (who leads next time) is left out as well; a
bare "Protokoll:" and day, time and place are not in the list on purpose. The ignored test
`chat_minutes_in_a_real_outline` files a message with an "Anwesend:" line and does not assert
on it.

Also here: three test names and a constant still carried the real meeting's date, which the
search of §14 had missed (it looked for the date with a space, not as part of a name);
renamed, and the search now covers names.

## 16. The chat template has the house's shape (2026-12-03)

The owner's word: the default chat template should look like the minutes the house writes (a
heading per topic, "Background", "Outcome" with a marked line per result, "Next Plenum –
Agenda"), not like the short list of labels it was. `protocol::DEFAULT_CHAT_TEMPLATE` is that
now, and `protocol::topic_blocks` writes the template's topic block once per topic of the
open page (`{{topic}}`, `{{n}}`); `{{topics}}` still works. The template between `b320999`'s
and this one was never deployed, so `former.rs` has no entry for it. Not read by a second
model. Tests: `the_template_filled_in_the_way_the_house_writes_minutes_is_read` (new),
`the_template_of_a_full_meeting_has_its_topics_and_open_tasks`,
`a_link_or_confidential_meetings_template_has_no_wiki_content` and
`the_template_is_shortened_at_a_close_without_minutes_and_the_commands_is_not` (their expected
text is the new template's). To judge: without topics the block stands once as "## 1." with
nothing after it; "Next Plenum – Agenda" entries are read as postponed (they come onto the next
page), as before.

## 17. Background/Outcome on pages; one vocabulary for both readers (2026-12-03)

The owner's word (after §16): the wiki page too in the house's shape, and "as many different
styles and words as possible" read, not only the one way. What changed, where to look, and
what to doubt. Written before the review that follows it (§18).

**Changed.**

- `record.rs`: more labels in `LABELS` (decisions, rejections, postponements, tasks, done,
  questions, information, and a larger group read for nothing: "Proposal", "Idea", "Status",
  "Concerns" …), more markers (👍 👎 📌 ⁉ 🤔 ‼ 🔔), numbered labels ("Decision 2"),
  `loose_label` ("[Decision] x", "(ToDo) x", "Decision – x", "TODO x", "**Outcome** x"),
  `postponed_after` ("Tool shelf: postponed", "X (vertagt)"; messages only), `ALONE` (a
  section's name on a line of its own), a result's text that says what it is ("Outcome: ✅ x",
  "Ergebnis: Beschluss: x"), a heading "## Report: the finance group" is a topic. New for the
  page readers: `line_item`, `heads`/`Heads`, `outcome_label`, `only_postpones`, `is_entry`.
- `page.rs`: `result_label`, `decision_in`, `postpones` ask `record.rs` after their old exact
  forms (so what was read before reads the same, to the letter); `Sections` (the list under a
  label that stands alone); `BACKGROUND`/`OUTCOME` in `topic_block`, `carried_block`,
  `postponed_block`; `carried_block` keeps "From" first and turns the line that put a topic
  off into "Postponed last time: …"; `topic_block` defuses every label and marker of a `!top`.
- `protocol.rs`: `extract` reads tasks by `record::line_item` and the lists under labels;
  `DEFAULT_TEMPLATE`'s help, `example_doc_text` (no table of people any more) and the
  overview's how-to in the new shape; `former.rs` has production's example
  (`example_2026_11_08`) so an unedited example follows.
- Tests: `record/tests.rs` (`a_decision_is_read_however_it_is_written`, `a_task_…`,
  `what_is_put_off_…`, `what_nobody_marked_is_still_read_as_nothing`,
  `every_label_is_in_one_group_…`), `page.rs` (five at its end), `chat_flow/tests/follow.rs`
  (`a_page_written_the_way_the_house_writes_minutes_closes_with_its_results`,
  `a_page_with_the_label_of_before_still_closes_with_its_results`). Tests that wrote into the
  bot's "**Result:**" block write below "**Outcome**" now; `the_overview_lists_…` expects the
  overview's own "Open tasks" list to read as tasks (a list under that heading is one now; the
  overview is never read for them).

**To doubt** (the requirement that nothing is read as a decision or a task that nobody marked
as one stands against "as many ways as possible"; each widening is a place to look):

- every new word in `LABELS`: is it said of things that are no decision/task/postponement?
  Three were taken out again after tests caught them ("Aktion", "Closed", "Confirmed");
- `loose_label`'s dash form ("Decision – x"): titles have dashes more often than colons;
  it is off inside an agenda's list, and only exact labels of items take it;
- the "TODO x" form (needs two more words);
- `ALONE`: nouns only; a word like "Vertagt" alone is deliberately not in it;
- `Sections` on pages: a heading that is a label ("## Tasks", "### Beschlüsse") makes the
  bullets below it tasks/decisions, also after text; a topic the bot writes from `!top` cannot
  do so (`topic_block`), a topic a person names "Decisions" can;
- `postponed_after` in messages: "X: vertagt" puts X off (it is asked after the
  "Topic: ✅ text" form, and not in an agenda's list);
- a page's reading changes for pages closed in the last 30 days only as far as they have such
  lines: `follow.rs` then follows the new reading (§13's open point "a new version that reads
  pages differently"). Nothing of this branch is deployed, so the first deployment baselines
  pages closed by `b320999` at the first check.
- `chat_minutes_in_a_real_outline` and `a_page_in_a_real_outline` (ignored) were adjusted to
  the new block but not run.


## 18. Third review (of §14 to §17)

By a second model, on 2026-12-03, of the uncommitted tree as §17 left it (515 passed). Probed
with invented minutes in many styles (chat and Outline's Markdown); every finding below was
first a failing test. Fixed where the fix was clear and local; the rest is for the owner.

**Fixed** (each test failed before its change):

1. *Late chat minutes never reached the decision list of a page closed with a decision*
   (`chat_flow.rs` `apply`). Their first block's heading, `### [title](link)`, is the close's
   own heading now that both have the page's link, so `decisions.text.contains(…)` took it for
   landed: nothing was appended, and `listed` was set. A first block for a page that has one
   already is now "(chat minutes <day, time>)"; the `listing` retry finds it by that heading.
   Test: `late_chat_minutes_reach_the_decision_list_of_a_page_closed_with_a_decision` (with a
   lost append).
2. *A partial withdrawal whose write lost its answer forgot what stayed* (`sync_section`). The
   cut's `left_of` was saved only after the write; on the retry the pairs no longer have the
   part, the cut is None, and the thread said nothing was kept while lines were under the
   withdrawn notice. `state::Writing` carries `left_of` now (serde default), taken over where
   the lost write is recognised. Test:
   `a_part_withdrawn_whose_write_lost_its_answer_still_says_what_stayed`.
3. *`cut_withdrawn` took the bot's own line in Outline's spelling for a person's* (`minutes.rs`).
   It compared the wiki's line with the message's (`pairs[i].chat`); the merge compares with
   the line as Outline gave it back (`pairs[i].wiki`). A "Posted … [View in Matrix](…$m2…)"
   line that Outline writes with `%24` (the code says it may: `follow.rs` `note_update`,
   `takeover_tests.rs`) was "moved" under the withdrawn notice and the thread told "kept".
   Test: `a_withdrawn_part_in_outlines_spelling_is_the_bots_and_goes_whole` (the `%24`
   spelling is taken from those comments, not checked against Outline here).
4. *A topic named like a label made its points tasks/decisions* (`protocol::extract` via
   `page::Sections`), while `page::topics` read the same heading as a topic, not reached, and
   carried it: on a page made by production ("### Aufgaben", its thoughts as points, as the
   production template's help asks, then "**Result:**") the points became open tasks. A
   heading at the topics' level inside "Topics" is a topic's title now
   (`page::topic_headings`, `Sections::topic`); a deeper "#### Tasks" and the page's "## Tasks"
   still open a list. Test: `a_topic_named_like_a_label_is_a_topic`. (§17's "a topic a person
   names Decisions can" is no longer so.)
5. *The same in a message*: the chat template writes the page's topics as "## {{n}}. {{topic}}",
   and §17's numbered labels made "## 1. Aufgaben" a task section ("## 2. Entscheidung" and
   the line below it a decision). A heading or bold line with a leading number is a topic
   (`record::parse`); "Decision 2" and "Beschluss 1:" stay labels. Test:
   `a_numbered_heading_is_a_topic_whatever_its_title`.
6. *"**Outcome**" and below it "Vertagt"* read as discussed (not carried: the topic was lost
   from the next page) although "Outcome: vertagt" reads as not reached; and in a message
   neither put the topic off. Both readers now put the topic off when the result says only
   "not now" (`page::read`'s `only_later`; `record::parse` emits the topic as postponed).
   Tests: `a_result_that_says_only_later_below_its_label_is_not_reached`,
   `a_result_that_says_only_later_puts_its_topic_off`. `a_page_in_the_wiki_is_read_the_same_way`
   pinned "**Result:** not reached" as nothing postponed; it now expects "Projector" put off,
   as `page::topics` reads that page (the one-vocabulary requirement), so its expectation was
   changed.
7. *A decision continued after a Shift-Enter was in the box twice* ("Garten: we buy one" from
   `page::topics`, "Decided: we buy one from the cash box" from `extract`; production had this
   too). `page::topics` reads `protocol::joined_lines` now; that function kept no empty lines
   and joined text onto a label alone ("**Background**\nThe yellow …"): both fixed, joining
   after "Task:"/"Decision:" kept as production had it. Test:
   `a_decision_continued_after_shift_enter_is_in_the_box_once` and new assertions in
   `a_page_in_the_shape_the_house_writes_minutes_in_is_read`.
8. *A carried topic's tasks opened again at every close*: `carried_block` defused checkboxes
   but not "➡️ …", "ToDo: …" or the points under "**Tasks**"; ticked off in the next page's
   open tasks, the task came back from the carried topic. They are plain points now ("Item:
   Tasks" for the label). Test: `a_carried_topics_tasks_are_not_tasks_again`.
9. *"TODO list is on the fridge"* was the task "list is on the fridge" (`loose_label`). Test:
   `a_todo_list_is_no_task`.
10. *"Moderation & Protokoll: Anna"* (two labels joined) stayed on the page (`people_label`).
    Test: `a_label_of_people_joined_from_two_is_one_too`.

Docs: CHAT-MINUTES.md §2 (joined people labels), §5 (numbered headings, "Outcome: vertagt", the
markers 👍 👎 📌 ⁉️ 🤔 ‼️ 🔔 that `MARKERS` has and the table did not); PLENUM-PAGES.md §4.3, §4.4
step 2, §16.

**Left for the owner** (behaviour unchanged; each seen in a probe, example and recommendation):

- *Words of "later" as labels* (`LABELS` Deferred: "later", "später", "next time", "nächstes
  mal", "on hold", "delayed"; `postponed_after` with "noch offen", "bleibt offen"):
  "Nächstes Mal: bitte Tassen mitbringen" puts off "Garten: bitte Tassen mitbringen", "Später:
  Kuchen in der Küche" and "Next time: bring cups" become topics of the next page
  (`postponed_block`), "Kosten: noch offen" puts off "Kosten". Recommendation: keep these words
  where a result says only "not now" (`only_postpones`), drop them as "Label: text" and after a
  colon; keep "vertagt", "verschoben", "postponed", "deferred", "zurückgestellt" there.
- *A decision label whose text says it was not decided*: "Beschluss: vertagt", "Entscheidung:
  nächstes Mal, wenn mehr Leute da sind", "Decision – deferred until spring", "Decision:
  pending", "Decision: none, we talk again", "Einstimmig: alle waren dagegen" are decisions.
  On pages "Decision: postponed" was a decision in production too, so a change makes
  production pages read differently. Recommendation: in both readers a decision whose text
  starts with a word of postponement is put off, one that is "none/pending …" is nothing.
- *Label words said of other things*: "Resolved: the heating works again", "Accepted: 3 new
  members", "Passed: …", "Entscheid: liegt bei der Hausverwaltung" (decisions); "Next steps:
  see you in January", "Action: none yet, we wait for the landlord", "Follow-up: Ben said it
  was fine", "Auftrag: Hausverwaltung hat den Keller geräumt" (tasks); "Done:", "Gemacht:",
  "Abgeschlossen:" (done; closes a task only with three words in common, so harmless).
  Recommendation: drop "resolved", "accepted", "passed", "entscheid", "follow-up(s)",
  "auftrag" from the labels of items, keep "next steps" only as a label alone.
- *The dash and bracket forms*: "Approved - by the landlord? We don't know yet." and
  "(Decision) making is hard, said Ben." are decisions; "Entscheidung – ob wir einen Rasenmäher
  kaufen" in a topic's Background (the goal) is a decision; an agenda without a label ("1.
  Begrüßung / 2. Beschluss – Kellerfarbe / 3. Aufgaben – Verteilung") gives the decision
  "Kellerfarbe" and the task "Verteilung" (only a labelled agenda is protected).
  Recommendation: the dash form for the singular labels only and not in a numbered list.
- *A result that begins with "vertagt"* ("Ergebnis: vertagt, zu wenige da", "Vertagt auf
  Januar" below "**Outcome**") is discussed, not put off, in both readers. Recommendation: put
  off when the first word is one of postponement and nothing in the topic is decided.
- *`ALONE` in a Background*: "Entscheidungen" alone and below it "* 2024 neuer Zaun" (history)
  are decisions of this meeting.
- *The box's glance* (`record::parse(Source::Wiki)` of the page): a topic named "Fragen",
  "Termine" or "Nächstes Plenum" still opens a section there, so its points show in the box as
  open questions, information or the next plenum's agenda; and a `!top` line "Next plenum:
  talk about the shed" (not defused by `topic_block`, which defuses decisions, tasks and
  results only) shows as the next plenum's agenda. No decision or task; recommendation: the
  same topic-heading rule there, and defuse `Next`/`Agenda` labels in `topic_block`.
- *Under-reading*: "TOP 1: Heizung" on a plain line is no topic in a message (the items have
  no topic); "**Outcome**", an empty line, then the result: the label's section ends at the
  empty line (by design, §5); attendance labels not in `PEOPLE` ("Anwesend sind:",
  "Anwesende Personen:", "Gäste:", "Protokoll: Ben" on purpose) stay on the page.
- *Pages read inside code blocks and tables*: `extract`/`page::topics` read "Decision:" (as
  production did) and now "✅ …" inside a fenced block, and "| Beschluss: x | … |" in a table's
  first cell; the chat reader reads neither.
- *Reordered parts*: a withdrawn message's part that people moved above an earlier one may not
  be matched (`merge::matches` keeps order); it is then not cut and its lines stay as people's.

**Not verified**: the `%24` spelling of (3) and every other statement about Outline's
spelling (the ignored tests against a real Outline were not run); the Matrix side
(transaction reuse) of `follow.rs`; `html.rs` (outside this scope). The pin following and the
overview's reset in `follow.rs` were read and found right (`sync_pin` runs every tick, so a
crash between the save and the pin is caught up).

Result, measured with `tools/bots/bot-local.sh plenum-bot all one-page` after the last change:
`test result: ok. 526 passed; 0 failed; 8 ignored; 0 measured; 0 filtered out` (515 before, 11
new tests), clippy with `-D warnings` and `cargo fmt --check` clean.

## 19. Narrowed after the third review; German and English alike (2026-12-03)

The owner's decision on §18's open points ("a decision that is missed stays on the page and
can be marked; one that is made up goes into the lists unseen"), and the owner's word that
minutes may be written in German as well as in English. Written before the review of it
(§20).

**Taken out or narrowed** (docs/PLENUM-PAGES.md §16 has it for users):

1. *"Not now" words are no labels.* `LABELS`' Deferred group keeps the words of postponement
   ("vertagt", "verschoben", "postponed", "deferred", "not reached", "nicht besprochen" …).
   "später", "next time", "nächstes Mal", "on hold", "noch offen", "pending" … are
   `record::LATER`: read only as all a result says (`only_postpones`, `puts_off`), not as
   "Label: text" and not after a topic (`postponed_after`).
2. *A decision that says "not now" decides nothing* (`record::settled`, `puts_off`; in
   `parse`'s `emit` the topic is what is put off; on pages `decision_in` and `postpones`).
   `puts_off` is also what a result is asked (`page::read`, `Section::Outcome` in `parse`):
   the word alone, a label of postponement and then punctuation or one of `UNTIL` ("auf",
   "bis", "until", "to" …), or a `LATER` word and then a comma or the like. "None, and why"
   is no entry (`NOTHING` in `entry`).
3. *Words out of `LABELS`*: resolved, accepted, adopted, passed, entscheid, verabschiedet,
   nicht beschlossen, follow-up(s), auftrag, aufträge. "next steps"/"nächste schritte" only
   above a list (`ALONE_ONLY`, asked in `inline_label` and `loose_label`).
4. *`loose_label`*: no dash form, no round brackets. "[Decision] x", "TODO x" and
   "**Outcome** x" stay. (`postponed_after` keeps "X – postponed" and "X (vertagt)", with a
   label of postponement only.)
5. *A list under a label counts where the result stands.* Not literally "only below
   Outcome", which is what was put to the owner: minutes without that label ("Beschlüsse:"
   and a list, the commonest shape in a message) must still read. So: on a page, in a topic
   that has a result's label, only below it (`page::places`' `about`, `Sections::skip`, and
   `read`); and in both readers not below a label of what a topic is about
   (`record::ABOUT`, `Heads::Background`; `Sections::about`, `about` in `parse`) up to the
   result's label, another label that opens no list, the next topic, and in a message a
   heading. The owner was told of this difference.

**Added for German and English alike**: counterparts in `LABELS` (vereinbart, abgemacht,
geeinigt, bewilligt, Mehrheitsbeschluss, "wir haben entschieden", "Antrag angenommen" /
"we have decided", "it was agreed", "majority decision", "motion passed", "decided against",
"put off", "not discussed" …), in `ALONE`, in `PEOPLE` ("Anwesend sind", "Es fehlen",
"Protokollführung", "Gesprächsleitung", "Attending", "Apologies", "Notes by", "Facilitated
by"; not "Gäste"/"Guests"/"Leitung", which are topics as often and whose line would be left
off the page), and a plain line "TOP 1: Heizung" / "Item 3: Bins" as a topic
(`numbered_topic`).

**Found by the German twin test and fixed**: in a message, "**Outcome**" (or
"**Ergebnis**"), an empty line, and then the result was no result: a label's section ended
at the gap (§18 lists it as "by design"). It is how the chat template is filled in, and it
kept "Vertagt auf das Frühjahr" there from putting the topic off. The result's label now
waits over one gap for its first line (`waits` in `parse`); a label of items does not ("an
empty "Tasks:", then the minutes go on" would make tasks of text), and what an unmarked line
below the result's label becomes is a result, never a decision or a task.

**What changes for what production wrote or read** (nothing of this branch is deployed):
chat minutes with "Resolved:", "Auftrag:", "Aufträge:", "Next time:", "Nächstes Mal:",
"Offen geblieben:" as labels read for nothing there now (`minutes.rs` tests: `TAKEN_OUT`,
`the_labels_taken_out_are_read_for_nothing`; `OLD_LABELS` lost these seven). On pages
"Decision: postponed" and "Decision: none" are no decisions any more, and "Ergebnis: vertagt
auf Januar" is not reached instead of discussed (`german_labels_and_results_on_the_same_line`
pinned "discussed" since production; changed with the reason in the test).

**Tests changed, and why**: the tables in `record/tests.rs` lost the dash and bracket forms
and the words taken out, which moved into `what_nobody_marked_is_still_read_as_nothing`;
§18's `a_result_that_says_only_later_below_its_label_is_not_reached` pinned "Vertagt" and a
second line as discussed, now not reached (decision 2); `a_topic_named_like_a_label_is_a_topic`
and `a_list_under_a_label_is_what_the_label_says` put their lists below "**Outcome**"
(decision 5); `a_carried_topics_tasks_are_not_tasks_again` expects three tasks before (the
list under "**Tasks**" stands in the background). New: `a_decision_that_says_not_now_puts_its_topic_off`,
`a_result_that_says_later_and_why_puts_its_topic_off`,
`a_list_under_a_label_in_the_background_is_no_decision_and_no_task`, `a_numbered_line_is_a_topic`,
`german_and_english_words_are_read_alike`, `minutes_in_german_read_as_their_english_twin`,
`more_labels_of_people_in_german_and_english` (record); `a_list_under_a_label_in_what_a_topic_is_about_is_not_read`,
`what_was_taken_out_is_read_for_nothing_on_a_page` (page);
`a_page_written_in_german_closes_with_its_results` (follow).

**To doubt**:

- `puts_off` after a label of postponement: "Outcome: verschoben auf Samstag" (an event
  moved to a day) carries the topic on. Chosen: a topic carried once too often is deleted on
  the next page, one not carried is lost.
- `UNTIL` and the punctuation after `LATER` words: are there decisions that begin so?
- decision 5 has state in three places (`places`, `Sections`, `parse`); do `extract` and
  `page::topics` still agree on every page (the result box takes from both)? A bare label
  right after a list item without an empty line is a continuation of that item in a message
  (Markdown), so "Fazit" there ends no background: the template has empty lines.
- `emit` in `parse`: a postponement whose text itself says only "not now" ("⏳ next time")
  now names its topic, and is nothing without one.
- §18's fixes (ten) have not been read by anyone but their author.


## 20. Fourth review (of §18's fixes and §19)

By a second model, on 2026-12-03, of the uncommitted tree as §19 left it (537 passed). Probed
with invented minutes in German, English and mixed, as chat text and as Outline returns pages
(paragraphs, `* ` items, literal `\n`, `\`), plus two randomised probes (removed again): one
built pages from ~55 kinds of lines (labels in every form, lists, markers, results, deeper
headings, Shift-Enter pieces) and compared `protocol::extract` of each topic alone with
`page::topics`' decisions and reading (20 000 pages); one ran `topic_block` and `carried_block`
over random topics and read the result as the next page (with "We talked." below its
"**Outcome**"). Every finding below was first a failing test; each test was checked to fail
without its change.

**Fixed:**

1. *Requirement 4: a `!top` whose title is a decision decided in the chat minutes.*
   `topic_block` gave "Item: " only to a title that is a label alone; "!top Beschluss:
   Fahrradkeller umbauen?" became the heading "### Beschluss: …", the chat template writes the
   page's topics as "## 1. Beschluss: …", and `record::parse` read that heading's inline label
   as the decision "Fahrradkeller umbauen?" (§18's fix 5 covered a numbered heading's label
   alone, not "label: text"). Now a title that is a decision, task or result on its line gets
   "Item: " (`page::topic_block`), and a numbered heading is a topic also with a label and text
   in its title (`record::parse`). Tests: `a_topic_from_the_chat_whose_title_is_a_decision_decides_nothing`
   (page.rs, renders the chat template from the page's titles and reads it),
   `a_numbered_heading_with_a_label_in_its_title_is_a_topic`. Changed test:
   `a_chat_item_changes_nothing_else_and_decides_nothing` (engine/tests/meetings.rs) pinned the
   heading "### Decision: Kasse an Anna …"; it is "### Item: Decision: …" now, which is what the
   test's name asks for.
2. *Requirement 3: a dated postponement lost the topic in chat minutes.* "Vertagt: auf Januar",
   "Postponed: to January", "⏳ 22.11." under a topic were nothing (`emit` dropped a postponed
   entry that is only a date), while the page reads the same line as not reached. With chat
   minutes only what they postponed is carried, so the topic was lost. A marked one under a
   topic now puts that topic off; a point of the template's "Postponed:" after all topics that
   is only a day is still nothing. Test: `a_postponement_that_names_only_a_day_puts_its_topic_off`.
3. *Requirement 7: a topic named "Agenda …" (or a "#### Agenda" inside a topic).* `extract`
   skipped everything below an agenda heading, `page::topics` read its decisions: the box showed
   a decision the decision list never got. An agenda heading inside the topics area is no agenda
   for `extract` now (`page::Places::inside`); the old template's agenda outside it is skipped
   as before. Pre-existing in production; the only disagreement the randomised probe found.
   Test: `a_topic_named_agenda_is_read_by_both_readers`.
4. *§18's fix 7 (`joined_lines`) joined a list onto a label alone.* "Aufgaben:" Shift-Enter
   "* Ben bestellt" Shift-Enter "* Cara fragt" was the one task "Ben bestellt * Cara fragt";
   "**Decisions**" with such points was nothing. A point after a label of items alone starts a
   line of its own; "Task:" Shift-Enter "Ben orders it" still joins (production did). Test:
   `a_list_after_shift_enter_below_a_label_is_its_points`.
5. *Background in a message ended at the result's label alone only.* "**Hintergrund** … /
   Ergebnis: lange geredet / Beschlüsse: / - wir räumen ihn aus" read no decision in a message,
   the same on a page read one. The result on its label's line ends the background in `parse`
   too. Test: `a_result_on_its_labels_line_ends_the_background`.
6. *`PEOPLE`: "Es fehlen" lost content.* "Es fehlen:" with a list of missing tools, "Es
   fehlen: zwei Stühle", "**Es fehlen**" and the line below were left off the page. Taken out of
   `PEOPLE` (still a label read for nothing). Test: `what_is_missing_is_no_attendance`; changed
   test: `more_labels_of_people_in_german_and_english` pinned "Es fehlen: Cara" as left out
   (wrong by "a false match loses content"); it now keeps "Es fehlen: zwei Leitern".
7. *A label only above a list, with a typo, was a task*: "Nächste Schrite: wir sehen uns im
   Januar", "Next stpes: see you in January" (`only_above_a_list`). Test:
   `a_label_only_above_a_list_is_none_with_a_typo_either`.
8. *Umlauts written as two letters were read only where a list happened to have both
   spellings*: "Arbeitsauftraege:", "Zurueckgewiesen:", "uebersprungen", "beim naechsten Mal",
   "auf naechstes Plenum vertagt", "Klaerungsbedarf:", "Protokollfuehrer:",
   "Gespraechsleitung:" were nothing; a decomposed umlaut (macOS, PDFs) neither. Every list is
   compared folded now (`record::fold`, `listed`, `folded_labels`, made once: the timing test
   went over 3 s without that). Test: `umlauts_written_as_two_letters_read_alike`.
9. *"Not now" missed, the topic read as discussed and lost*: "erneut vertagt", "wieder
   vertagt", "nochmal verschoben", "postponed again", "postponed again until January"
   (`AGAIN`), "Vertagt aus Zeitgründen" / "postponed as Anna is away" (`UNTIL` "aus", "as"),
   and results in words that had a counterpart in one language only (added to `LATER`, so
   read only as all a result says, never as "Label: text"): "noch keine Entscheidung" / "no
   decision", "zu besprechen" / "to be discussed", "pausiert" / "on hold", "auf Eis gelegt" /
   "on ice", "nächstes Treffen", "nächste Sitzung" / "next meeting", "remains open", "left
   open" / "bleibt offen", "offen geblieben", "at the next plenum/meeting" / "beim nächsten
   Plenum/Mal", "nicht behandelt" / "not dealt with", "nicht dazu gekommen" / "didn't get to
   it". Test: `postponed_once_more_and_in_the_missing_counterparts_puts_off`.
10. *Counterparts missing in `LABELS`/`ALONE`*: "we decide" (of "wir beschließen"), "decided
    by majority", "passed by majority" (of "mehrheitlich beschlossen"), "postponement" /
    "vertagen" (of "Vertagung" / "postpone"), "Assignments" alone (of "Arbeitsaufträge"). In
    `german_and_english_words_are_read_alike`.

Docs: PLENUM-PAGES.md §16 (the whole `ABOUT` list, umlauts, "erneut vertagt", a `!top` title
with a label and text), CHAT-MINUTES.md §5 (a dated postponement under a topic).

**§18's ten fixes, judged:** 1 (late chat minutes' heading, `listing` retry), 2
(`Writing::left_of`) and 3 (`cut_withdrawn` against `.wiki`: a placed pair's key equals its
line by construction of `merge::held`, so a placed line is the bot's) are right; their tests
fail with the fix reverted (checked). The mirror case of 1 (chat minutes listed before the
close, the close then finding "[title](link)" and skipping its own block) cannot happen: `apply`
runs only once the meeting is closed (`file`). 4 (`places`/`Sections::topic`) is right; the
randomised probe found `extract` and `topics` agreeing on every page but for item 3 above. 5 was
incomplete (item 1 above). 6 (`only_later`) is right. 7 was right for decisions continued after
Shift-Enter but joined lists onto a label alone (item 4). 8 (carried tasks) is right: the
randomised probe found no carried topic that decided, gave a task or put itself off again on the
next page. 9 and 10 are right.

**Left for the owner** (behaviour unchanged; recommendation each):

- *A decision that begins with a "later" word and a comma is a postponement*: "Decision: Next
  time, Anna facilitates.", "Beschluss: Später, nach 22 Uhr, ist Ruhe im Hof.", "Decision:
  open, as before" decide nothing and carry the topic (`puts_off`'s comma rule after `LATER`).
  Narrowing it (a conjunction after the comma: wenn/when, weil/because …) would turn "Beschluss:
  später, zu wenige da" into an invented decision, the worse failure by the owner's rule; the
  current reading costs a missed decision (visible on the page) and a carried topic.
  Recommendation: keep.
- *`NOTHING` drops real entries*: "Beschluss: Niemand, der nicht hier wohnt, bekommt einen
  Schlüssel.", "Decision: nothing (except bikes) in the hallway", "Task: Nobody, except Ben,
  locks the cellar" are no entries. Recommendation: no entry only when nothing follows the
  closing bracket and the comma is not followed by a relative pronoun or "außer/except"; or
  take "niemand"/"nobody"/"nichts"/"nothing" out of `NOTHING`.
- *`ABOUT` has "Status", "Stand", "Problem", "Situation"*: in a topic without a result's label,
  "Status:" with a list and then "Beschlüsse:" with a list reads no decision (both readers
  agree). By §19's decision 5; these four words are common section names in hand-written
  minutes. Recommendation: keep "Background/Hintergrund/Kontext/Ausgangslage/Beschreibung" and
  drop the four.
- *Long-standing `PEOPLE` words*: "## Moderation" and the line below it ("Wir wechseln uns ab")
  leave the page (a topic about facilitation); "Apologies: the cake was late" too (new in §19,
  contrived). Recommendation: "moderation" as a label with a colon only, not as a heading.
- *`numbered_topic`* takes "Beschlüsse:" / "Punkt 1: wir streichen den Keller" as a topic (the
  decision is missed, production read it) and "TOP 3 Beschluss: wir kaufen Farbe" as a topic
  named so. A missed decision; the opposite (production: "TOP 2: Garten" after "Beschlüsse:" was
  a decision) is worse. Recommendation: keep.
- *"Beschluss: Verschoben auf Samstag wird der Putztag"* (an event moved to a day) carries the
  topic and decides nothing: §19's own doubt, confirmed; cheap.
- *Asymmetries left*: "TODO x" has no German form (Germans write "TODO" too); "Agenda item 3:"
  is no numbered topic (two words), "TOP 3:" is; `Rejected` has "verworfen", "keine Zustimmung"
  without English counterparts ("discarded", "no consent"). Recommendation: add if wanted.
- §18's list stands otherwise (code blocks and tables on pages, the box's glance from
  `record::parse(Source::Wiki)`, reordered parts).

**Not verified**: Outline's real spelling of a list typed after Shift-Enter (item 4 assumes
`\n* `); every statement about Outline's Markdown (the ignored tests against a real Outline were
not run); the Matrix side.

Result, measured with `tools/bots/bot-local.sh plenum-bot all one-page` after the last change:
`test result: ok. 547 passed; 0 failed; 8 ignored; 0 measured; 0 filtered out` (537 before, 10
new tests), clippy with `-D warnings` and `cargo fmt --check` clean.

## 21. After the fourth review: four corrections (2026-12-03)

The owner's word on §20's open points: correct what should be corrected. Done by the author
of §19, read by no second model; the suite is what checks it.

1. *A decision that begins with "nobody"/"nothing" and goes on as a sentence is a decision*
   (`entry`, `GOES_ON`): after the comma a relative pronoun, "außer"/"except" and the like;
   after "(" when text follows the closing bracket. "None, and why" is still nothing. Test:
   `a_decision_that_begins_with_nothing_and_goes_on_is_a_decision`.
2. *`ABOUT` lost "status", "stand", "sachstand", "problem", "situation", "anliegen"*: they
   head a report as often, and in a topic without a result's label nothing ended them, so a
   "Beschlüsse:" list after them was not read. Test:
   `a_report_under_status_does_not_hide_the_decisions_after_it`.
3. *A line is left off the page as attendance only when it reads as names and nothing else*
   (`names_like`, `WITH_NAMES`; in `people_label` for "Label: text", in `people_lines` for
   the lines under a label alone, where the label itself stays when text that is no names
   stands right under it). §20 had "## Moderation" as a heading taking its heading and the
   line below it off the page; "Moderation: wechselt ab Januar monatlich" lost its whole
   line. What is not surely names stays on the page: the cheaper failure is an attendance
   line that stays ("anna" alone in lower case under "Anwesend:", "Anna macht Protokoll").
   Left: two capitalised words that are no names under such a label ("## Moderation", "Neue
   Regeln") still read as names. Test:
   `a_topic_named_like_a_label_of_people_keeps_its_text`.
4. *"Agenda item 3: Bins" is a topic* (`numbered_topic`). Test:
   `an_agenda_item_with_its_number_is_a_topic`.

Left as they are, with the reviewer's and the author's recommendation: "Decision: Next time,
Anna facilitates." reads as put off (narrowing it would make "Beschluss: später, zu wenige
da" a decision again); "Beschlüsse:" and below it "Punkt 1: …" is a topic, not a decision;
"TODO x" has no German form; "verworfen" and "keine Zustimmung" have no English counterpart
that is not said of other things as often ("Dropped:", "No agreement:").

## 22. After the deployment of `78e31fe`: the list of points written first (2026-12-03)

The owner's question: people often write down the points first. Probed with eleven shapes
(labelled, numbered, bare "TOP 1: …" lines, on one line): the list was the agenda and nothing
of it a decision or a task, but "Top Punkte:" and "Themen heute:" were no agenda labels and
became topics named "Punkte" and "Themen heute", and "Tagesordnungspunkte" without a colon
was no label. Added to `LABELS`' agenda group ("top punkte", "top-punkte", "themen heute",
"heutige themen", "themenliste", "agenda items", "today's topics" …) and to `ALONE`
("tagesordnungspunkte", "themen", "topics", "top punkte", "themen heute", "heutige themen",
"agenda items"). An agenda's points are titles and are read for nothing, so a wrong match
here hides a list from the reader and invents nothing. Test:
`the_list_of_points_written_first_is_the_agenda`. Not read by a second model.
