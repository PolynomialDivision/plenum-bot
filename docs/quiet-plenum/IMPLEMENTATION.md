# Quiet plenum: what was built (2026-12-19)

The implementation of the plan in this directory (HANDOVER.md, CURRENT-STATE.md, EXAMPLES.md,
DESIGN.md, PLAN.md, written against `de30752`). The plan was checked against the code first;
where the implementation differs, §3 says how and why. Branch `quiet-plenum`, commits
`0a4d13c` (parser), `02cec92` (quiet rooms, result box), `79aef5c` (review fixes) and the
commits with these documents. Nothing was pushed or deployed. `mxbot-common` is unchanged.

## 1. What residents see

In a plenum's room the bot writes one message by itself, when a meeting starts:

> ⏰ **[House plenum](https://wiki.example.org/doc/house-plenum-2026-12-20)** starts at 19:00.

```
body:           ⏰ House plenum starts at 19:00. https://wiki.example.org/doc/house-plenum-2026-12-20
formatted_body: ⏰ <strong><a href="https://wiki.example.org/doc/house-plenum-2026-12-20">House plenum</a></strong> starts at 19:00.
```

`m.text` with `org.matrix.custom.html`, empty `m.mentions` (nobody is pinged), no reply or
thread relation. The name and the address are HTML-escaped; the plain body has no Markdown.

- Sent at the start and up to 10 minutes after it; from the second minute on it says "started
  at 19:00". A meeting the bot gets to later is not announced (a warning in the log).
- A confidential meeting (`!minutes confidential`, or `publication = "confidential"`) gets the
  same message without the link. `link` and `full` have the link.
- The page not there 5 minutes after the start (the wiki was down since before it was made):
  the message goes out without the link.
- Moved in the calendar while still to come: told at its new start. Cancelled: never told.
- A meeting the version before already reminded of (its reminder was this message's text) is
  not told again after the update.

Nothing else goes into a room unasked: no page announcement, reminder, fill-in template,
nudge that minutes are missing, summary, minutes as a message, closed note, 📥 reaction, thread
receipt, pin, edit of an earlier message, read receipt or typing notice. Answers to commands
(`!plenum`, `!top`, `!minutes …`, `!members`, `!link`, 📌 on a message) are sent as before;
invitations to and removals from the rooms happen as before.

What needs attention goes to the log (`warn!`) and, once each (a keyed message), to the admins'
own chats: minutes in a room that were not taken, lines of an edit that were not carried onto
the page, a page that no longer follows its messages, a result box that is left to people.

## 2. Architecture

- **The policy is the port.** `engine::Chat` (`src/engine.rs`) has one method that writes
  into a room, `announce_start`. The engine returns answers to commands (`Vec<Answer>`), and
  `main.rs` sends them in reply to the command. There is no `Notice` tag and no `sends` filter
  any more: a second automatic message would need a new method on the port. `main.rs` itself
  sends only: answers to commands, the reply to a 📌 reaction, `!link` answers.
- **The start** (`engine/meetings.rs::tell_start`): `Meeting.started` is a `Step` whose
  transaction id is saved before the send, so a retry after a crash or a lost answer is the
  same event to the homeserver.
- **Minutes from the room** are taken in silence (`engine/chat_flow.rs`); a failed save makes
  the event come again (`Outcome::RetryIn(60 s)` in `main.rs`) instead of being dropped.
- **One reading of minutes for the result**: `record::parse` (page and chat, German and
  English, the shapes people type) → `summary::decisions` (only decided / compromise /
  rejected, each with its detail lines, grouped by topic) → `summary::result_box` (the box's
  text). Pure, deterministic, local.
- **The box on the page** (`src/result_box.rs`, pure; `engine/close.rs::sync_box` does the
  I/O): see §5.
- **Following closed pages** (`engine/follow.rs`): §6.
- **Config** (`src/config.rs`): `[pages.plenum.<key>] decision_summary`; retired keys are
  still parsed and listed once at the start (`Config::retired`).

## 3. Differences from the plan

| Plan | Built | Why |
|---|---|---|
| A tag per outgoing message and a policy function that allows only the start | The other sends were removed, with their code, state transitions and settings; the port has one room method | A filter leaves every old path alive behind a switch; removing them makes a bypass a compile error and took ~4,000 lines out |
| Start message from the existing reminder, `remind_minutes = 0` | A step of its own at the actual start, with a window, "started at", and the upgrade guard | The reminder was tied to settings rooms could change and to the `messages` mode; a meeting moved or a bot restarted needed defined behaviour |
| Hidden ownership markers (HTML comments) around the generated section | No marker on the page: a stamp of what the bot wrote is kept in the state and compared by words and signs | The brief forbids assuming comments survive Outline; the bot's existing chat-minutes merge already proved the stamp against Outline's re-spelling (`merge::stamp`) |
| Rewrite the section on each sync | Intent saved before each write, confirmed only when a later read shows it; replace by Outline's `patch` with the exact text just read | No full-page overwrite, no lost update when a person saves in between, restart-safe |
| Keep the "meeting at a glance" box and filter it | The box is decisions only; tasks, open questions and postponed topics stay where they are (page, task list, next page) | Requirement: only actual decisions |
| Follow closed pages for 30 days | 30 days closely, then once a day for every meeting the bot keeps (60 per plenum), two pages a tick | "Changes to older wiki pages" without unbounded scans |
| Extend `protocol::extract` | A separate, richer reader (`record`) for the box; `protocol::extract` still feeds the decision list and the overview | The list's reader is line-based and its output is persisted and compared; changing it would rewrite existing lists. See §8 |
| No start message without a page | After 5 minutes without a page the start is told without the link | Found in review: an outage at the start would have meant no message at all |

## 4. Configuration

```toml
# off unless set; per plenum only (not in [pages])
[pages.plenum.house]
decision_summary = true
```

Default `false`. A table for a plenum that does not exist is refused at the start (as for the
other per-plenum page settings). house-infra (branch `quiet-plenum`, worktree
`quiet-plenum-work/house-infra`): `plenum.pages.plenums: {house: {decision_summary: true}}`
in `matrix.yml`, the template renders the key, `validate.py` checks the `pages` mapping
(known keys, types, plenum keys that exist).

Retired, still accepted, without effect, named once in the log at the start:
`[defaults] remind_minutes`, `[[plenum]] remind_minutes`, `[pages] messages`,
`[pages.plenum.<key>] messages`, `[minutes] nudge_days`, `pin`, `template`. Room settings
(`!plenum set`): `page_days` and `page_after`; stored `messages`/`reminder` values of rooms
are ignored.

## 5. The result box

```
:::success
**Result of the plenum**

**Laundry room**

- ✅ We buy a dryer for about 1,000 €.
  - It goes into the third bathroom.
  - Only from October to March.
- 🤝 Compromise: the old one stays until it breaks
- ❌ Rejected: a second freezer
:::
```

**What is in it.** A line of the minutes that is marked or labelled as a decision
(`✅`, `Decision:`, `Beschluss:`, `Approved:`, `Beschlossen:`, `Konsens:`, `Entscheidung:` …),
as a compromise (`🤝`, `Kompromiss:`) or as rejected (`❌`, `Abgelehnt:`, `Rejected:`), and the
points listed under an explicit "Decisions" label; in the minutes' own words, with the lines
that belong to it (nested points, further lines of its point). Grouped under the topic's
title. From the page and from the meeting's chat minutes together, each statement once.

**What is not.** Tasks (`➡️`, `ToDo:`, checklists), open questions, postponed or put-off
decisions, information, discussion, attendance and minute takers, a topic's background, a
decision that is hedged or negated by its own words ("probably", "not yet", "Beschluss: noch
offen", "kein Beschluss", a question, a proposal, struck-through text), what an earlier
meeting decided, the template's help. A word alone ("we decided to talk again") makes no
decision. No decision: no box (the page keeps the marker line where one would go).

**Whose it is.**
- The bot knows its box by the stamp of what it wrote (`OwnBox.written`). Outline's own
  spelling of the same text (list marks, escapes, empty lines) is the same stamp; a changed
  word, number or mark is not.
- Every write is recorded as an intent first (`OwnBox.writing`), then made, and counts once a
  later read finds it. Not found: tried again, three times in all, then given up
  (`BoxLeft::Lost`).
- A box that reads as anything else — changed by a person, removed, one the bot never wrote,
  two boxes, the box's text a second time on the page — is left alone for good
  (`OwnBox.left`), with one notice to the admins (none for a box the bot never wrote). It is
  never overwritten and never put back.
- Changes are made with Outline's `patch`: exactly the box as just read becomes the new box
  (or the marker line when no decision is left). A save by a person in between makes the
  patch find nothing; the next read then sees whose the box is.
- The box is never read as minutes (`page::without_box`), so it cannot feed itself.
- A change of the minutes is written once the decisions have read the same for an hour; a
  close writes at once. Repeated looks at an unchanged page write nothing.
- `decision_summary` off: the bot writes no box and touches no existing one; new pages have
  no marker line.

## 6. Synchronisation: what holds, and what does not

Holds (each covered by a test, §9):
- One start message per meeting start, across retries and restarts (same transaction id).
- A box write interrupted anywhere (before the call, after it with the answer lost, before the
  confirming read, across a restart) ends as one box the bot knows, or as a box left to people.
- Text people wrote on a page is not changed by the box: the bot replaces only its own box,
  byte for byte as read; everything else on the page is as it was.
- Closed pages: read every 15 minutes for 30 days after the meeting (or the last change
  followed), then once a day; at most two old pages per plenum and tick, longest unread
  first. A change is followed once the page has said the same for an hour. One page read per
  check, no search, no history.
- A state file from the version before loads; missing fields are defaults.

Does not hold / limits:
- When the read is not persisted (`page_checked_at`), so after a restart every kept page is
  read again once: at most 2 per plenum and minute for the old ones.
- Matrix delivery is at-least-once towards the homeserver with a stable transaction id; a
  homeserver that lost the transaction (or a bot identity that was reset) could show a start
  twice. A start is never sent later than 10 minutes after the meeting began.
- External success with a failed local save: for the box the intent is saved before the
  write, so the next read settles it. For the decision list an append is found again by its
  heading. If the state cannot be saved at all, the step stops and is tried again at the next
  tick; the health check reports it.
- An edit of the box that changes only ASCII punctuation or formatting (bold, a list mark) is
  not told apart from Outline's re-spelling and would be replaced at the next update.
- A box left to people stays theirs: there is no command to hand it back to the bot (delete
  `decisions_box.left` in the state by hand if ever needed).
- A person's own box titled "Result of the plenum" on a page keeps the bot from writing one.

## 7. Migration and compatibility

- **Config**: an old config starts unchanged (retired keys are read). The old image refuses
  `decision_summary`, so the image is rolled out before the config.
- **State**: new fields `Meeting.started`, `Close.decisions_box`; old ones kept
  (`remind`, `announce`, `box_written`, `summary`, `nudge`, `published*`) so that a rollback
  finds its state. The old version ignores the new fields (no `deny_unknown_fields` on the
  state) and drops them when it saves.
- **Existing pages**: a page closed by the version before keeps its mixed box (decisions,
  topics, tasks) untouched. When that page's minutes change later and the plenum has
  `decision_summary`, the old box is replaced by the decisions box if it still reads as the
  bot wrote it; if people changed it, it stays. A page closed less than an hour before the
  update gets the new box at its first follow-up. With `decision_summary` off no old box is
  touched.
- **After the update** the daily reading catches up on old pages: a page whose minutes were
  changed after its former 30-day window gets an "updated" block in the decision list then.
- **Messages from before** (announcements, pins, thread receipts) stay as they are: the bot
  edits, unpins and redacts nothing.
- **Wiki texts of the bot** (example minutes, chat-template document, overview) are renewed
  where they are still the bot's text (`former.rs`); ones people edited stay, including an
  edited chat-template document whose first line still says the template is posted.

## 8. Known limits of the reading

- Precision over recall: a decision written without a mark or label is not in the box
  ("Abstimmung: 7 dafür → angenommen", "wir kaufen eine Tonne ✅" with the mark at the end,
  a decision told in a sentence). It is still in the minutes.
- "Beschluss: Entscheidung beim nächsten Plenum" is shown as a decision (it is labelled as
  one); only the known words of putting off are recognised.
- The decision list / overview (`protocol::extract`) and the box (`record`) read with
  different rules: a hedged line labelled "Decision:" is in the list and not in the box; the
  detail lines of a decision are in the box and not in the list.
- In chat minutes a topic is recognised by "TOP n", a heading or a bold line; a numbered line
  ("1. Bins") is not a topic there, so its decisions appear without a group title.
- An unclosed `:::` notice is read as text.
- A page with thousands of topics takes seconds to read (quadratic in the number of topics);
  real pages have a handful.

## 9. Tests

Run with the repository's helper (path patch to the local `mxbot-common`, `Cargo.lock`
restored): `house-infra/tools/bots/bot-local.sh plenum all quiet` = `cargo test`, `cargo
clippy --all-targets -- -D warnings`, `cargo fmt --check`.

| When | Result |
|---|---|
| Baseline `de30752` | 542 passed, 0 failed, 8 ignored |
| After the parser (`0a4d13c`) | 555 passed, 0 failed, 8 ignored |
| After the quiet policy and the box (`02cec92`) | 569 passed, 0 failed, 8 ignored; clippy and fmt clean |
| After the review fixes (`79aef5c`) | 570 passed, 0 failed, 8 ignored; clippy and fmt clean |

`cargo build --release` (against the pinned `mxbot-common`, `Cargo.lock` unchanged): built,
3 min 56 s. The final run of the gate after the last golden case was added: 570 passed,
0 failed, 8 ignored; clippy and fmt clean. `tools/bots/check-bots.sh plenum` (the release
gate with `cargo-deny`) is the owner's step before the rollout (§11). The 8 ignored tests need a real Outline
(`OUTLINE_IT_URL`, `OUTLINE_IT_KEY`) and were **not run**: no Docker on the development
machine. They include the round trip of the box through a real Outline. Its substitute is
`FakeWiki.respell` (list marks, empty lines) and the stamp's own tests; if a real Outline
changed the box beyond that, the bot would leave such boxes alone and tell the admins, not
overwrite anything.

house-infra: `python3 -m unittest tests.test_validate.PlenumTests` (9 ok), the two template
tests for pages (ok), `make render ONLY=matrix-bots` with the test secrets, and the rendered
`plenum-bot.config.toml` loaded by the bot's `config::rendered` test (ok). `make validate`
and the integration test were not run.

50 tests of the version before were removed or renamed, 78 are new. Removed with their
behaviour: the `messages` modes, reminder, nudge, template message and its shortening,
📥 reaction and thread receipts, pins, edits of the bot's messages, the minutes as one
message, the room summary and its mentions (`membership::address`, wiki mention → Matrix
mention). New: `engine/tests/quiet.rs` (a meeting's whole life is one message; commands
answer; moved, cancelled, confidential, late, without a page, retries), `takeover_tests.rs`
and `inbound_tests.rs` against the mock homeserver (the event's exact content; no reaction,
redaction, state, receipt or typing request), `result_box.rs` (10 unit tests of the step),
`engine/tests/result_box.rs` (13: content, setting off, no decision, update, removal, box
removed or changed by people, race with a person's save, lost answer / failed write /
restart, a write that never stays, Outline's spelling, the box of the version before, a page
without marker, old pages once a day and two a tick, setting switched off while a change
waits), `summary/cases/*` (14 golden cases of minutes as people type them, invented content;
`house-dec-block` is the anonymised 6 December shape: two groups, five statements).

## 10. Review

Five independent review agents were started and stopped by the usage limit before they
reported; the owner then asked for one consolidated review by the implementer. It covered the
same five angles. Findings and what was done:

| Finding | Severity | Resolution |
|---|---|---|
| In chat minutes, lines at the margin after a point under a decision ("TOP 2: Garden", "postponed") became details of that decision | major (wrong content in the box) | fixed in `record.rs`, golden case `lines-after-a-point` |
| No start message at all when the page was missing for the whole window | major (the one message lost in an outage) | told without the link after 5 minutes; test in `quiet.rs` |
| A pending box change kept its page in the 15-minute tier for ever after `decision_summary` was switched off | minor | fixed in `follow.rs`, test |
| The chat-template document still said the template is posted before each meeting | minor | text fixed, former text registered |
| Stale comments about thread replies | nit | fixed |
| A failed admin notice about minutes that were not taken is logged and not retried | minor, accepted | the refusal has no state to retry from; the warning is in the log |
| Phrases that must not make a decision (negations, questions, proposals, "pending", struck through; quoted, in code, in a table) | checked | golden cases `said-but-not-decided`, `quoted-and-shown` |
| Every Matrix write of the bot and of `mxbot-common` | checked | only the sends of §1; no receipts, typing, reactions or redactions anywhere |

A second full review round by fresh agents was not run (usage limit; owner's instruction).

## 11. Rolling out (the owner's steps; nothing of this was done)

1. Push `mxbot-common` state as it is (unchanged) and the bot's branch; merge `quiet-plenum`.
2. `tools/bots/check-bots.sh plenum`, then `make update-bots` (pins the new image).
3. Merge house-infra `quiet-plenum` (adds `decision_summary` for the house plenum), deploy
   `matrix-bots`. Not before step 2: the old image refuses the key and would not start.
4. Watch the log at the start: the list of retired keys, no "not announced" warnings for
   meetings to come. At the next house plenum: one start message; after its close a box on
   the page; an edit of a decision on the page reaches the box about an hour later.
5. Optional later: remove the retired keys from house-infra (`remind_minutes`, `messages`,
   `minutes.nudge_days/pin/template`) once no rollback is expected.

**Rollback**: first take `decision_summary` out of the config (or deploy the house-infra
commit before), then pin the image before (`sha-de30752c960d`). The old version starts with
the state as it is: it knows nothing of `started` and `decisions_box` and drops them, sends
its messages again from then on (reminders, summaries for meetings not closed yet), and
leaves the new boxes on pages alone (it does not know it wrote them). After a later
re-upgrade those boxes are "not the bot's" and stay as they are.

## 12. Open

- Run the ignored Outline tests against a real instance (the box's round trip).
- First real meeting as the acceptance test (step 4).
- A decision without a mark or label is not found; if residents want that, it needs rules
  for sentences, with the risk of false decisions.
- One reader for list and box (§8) would end the two differing sets of rules; it changes
  what existing lists compare against and needs its own migration.
