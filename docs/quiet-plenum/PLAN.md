# Implementation plan

> Written before the implementation (2026-12-19). What was built: [IMPLEMENTATION.md](IMPLEMENTATION.md).

Planning only. Paths relative to plenum-bot except Infra (`../../house-infra`) and Common (`../mxbot-common`). Read [CURRENT-STATE](CURRENT-STATE.md), [DESIGN](DESIGN.md) and [EXAMPLES](EXAMPLES.md) first. Each numbered change is independently reviewable. Intermediate commits are development checkpoints, not release candidates. Run the relevant focused tests on each commit and the full local suite before integration. No production actions.

## Phase A | Characterize and control Matrix output

### 1. Capture today's contracts

- **Objective and motivation.** Establish reproducible evidence where this static review predicts behavior. Protect invisible work when replacing noisy tests.
- **Changes.** In src/engine/fakes.rs record every send, post, reaction, redaction, reply, edit, pin mutation and destination including attempted and accepted transaction IDs. Add fake wiki patch counters, injected failures before/after acceptance and a manual-write hook. In src/record/tests.rs and src/protocol.rs characterize D00–D40 separately for Chat, Wiki and template-wrapped wiki. Record actual old decisions/tasks, empty-marker behavior and redacted fixture text changes. Inspect discrepancies before modifying production code.
- **Dependencies and risks.** Baseline pins from HANDOVER. No test may require a resident identity or contact a service. Keep old behavior assertions separate from target oracles.
- **Tests and acceptance.** Local suite passes on baseline. A fake meeting shows all legacy effects even those bypassing Notice. Each example row has a baseline observation and independent desired oracle.
- **Commit** `test: characterize plenum inputs and record all Matrix effects`

### 2. Add a dedicated start renderer

- **Objective and motivation.** Plain body must stay readable. The trusted Markdown route exposes syntax.
- **Changes.** Add a start value and renderer in src/protocol.rs and src/main.rs, a typed Chat method in src/engine.rs and fake implementation. Use Common Message::html, quiet, escaping, URL validation and stored SendKey. Separate ordinary, late and confidential cases. Keep existing timers untouched in this commit.
- **Dependencies and risks.** 1. Verify URL resolution through outline::link and use vetted URL parsing. Existing confidential commitments take priority.
- **Tests and acceptance.** Snapshot exact JSON from DESIGN via Message::to_json. One anchor inside strong, one plain URL, correct local time, empty mentions. Test umlauts, ampersands, quotes, tag-like names, query escaping, invalid origin, missing link and no URL under confidential.
- **Commit** `feat: render linked plenum starts with independent plain text`

### 3. Replace advance scheduling with one durable start

- **Objective and motivation.** Quiet currently emits the wrong event. Do not repurpose the reminder flag that old quiet meetings mark done.
- **Changes.** src/state.rs Meeting/Step, engine/meetings.rs follow_calendar, tell_cancellations, tick_meeting, announce, remind, main ticker. Add defaulted delivery state and one-time upgrade interpretation from DESIGN. Preserve stable document identity, store intent before dispatch and returned ID after. Silence preparation, moves, returns, cancellation, reminder, nudge and post_template. Disconnect shorten_template even on old events. Keep prepare, retitle, waits_for_minutes, requested close and cancellation carry. Recheck time, current occurrence and document before sending. Bound retries to remaining window.
- **Dependencies and risks.** 2. Ticker time can differ from wall time after API delays. Use a testable clock. Prevent rekey or moves from resetting accepted starts.
- **Tests and acceptance.** At −30 and −1 minutes page exists and no send. At t=0 one correct event. Repeated ticks, restart, duplicate occurrence and move after delivery produce none further. At +2 minutes first recovery yields one “started”, at +5 or end none. Cover old quiet, old delivered and in-flight reminders, DST gap/fold, cancel, stale calendar and failure after acceptance. No duplicate accepted transaction.
- **Commit** `feat: schedule one durable announcement at plenum start`

### 4. Retire automatic wiki publication explicitly

- **Objective and motivation.** Existing wiki → room publishing, pinning and later edits conflict with the new contract even when they carry actual content.
- **Changes.** src/engine/close.rs close/room_text/note_publication, follow.rs follow_page/note_update, chat_flow.rs sync_pin, engine.rs Notice/sends. Remove automatic close, summary fallback, link-only and confidential confirmations, mention delivery, pin changes and legacy post editing. Do not synthesize published fields. Keep follow polling, decision document updates, tasks, topic carry and wiki content provenance. Keep legacy fields deserializable. Preserve requested access via 6. Document that old posts are historical and may be stale.
- **Dependencies and risks.** 1–3. Avoid an early return that skips wiki work. Old publication state must not trigger delayed sends or false wiki notes.
- **Tests and acceptance.** Revise engine/tests/{publication,close,pages,pins}.rs and chat_flow/tests/follow.rs. All publication modes, long pages, prior messages and later wiki edits produce zero post-start effects. Assert actual wiki/list diffs after close, editing and restart. Matrix send failures cannot block closure.
- **Commit** `refactor: separate wiki following from public publication`

### 5. Finish silent filing and surface exceptions safely

- **Objective and motivation.** Current replies can disclose content and keep a successful wiki import pending.
- **Changes.** In chat_flow.rs message/file/react/answer_messages/file_pending remove automatic refusals, reactions, receipt edits, conflict quotes and adopted/away/legacy threads. Preserve pending, skipped conflict information, withdrawal and late apply. In settings.rs change_setting remove secondary room broadcast. In main.rs on_pin suppress reply while retaining topic ingestion. Send no automatic DMs for routine success. Introduce private, deduplicated reason codes for unresolved conflicts/limit failures via existing health and operator paths, retain only necessary protected state. Test an unavailable admin channel.
- **Dependencies and risks.** 4. Avoid infinite pending because receipt flags never complete. Avoid erasing unresolved conflicts formerly cleared after a send. No leak of personal information through logs.
- **Tests and acceptance.** Fake chat rejects all post-start methods. File, edit, duplicate, move, undo, redact, conflicting edits, restored page, legacy migration and 📌 still work. Old pending receipts never replay. One unresolved incident has at most one private alert per episode. No admin DM available causes no public fallback.
- **Commit** `fix: make filing and reconciliation independent of room feedback`

### 5a. Close the gap between the ledger and local intake

- **Objective and motivation.** A transient store failure must not silently consume a Matrix event when the old public failure reply disappears.
- **Changes.** In main.rs inbound/on_said/on_edit and engine/chat_flow.rs message/take/edited_in_thread/redacted distinguish saved pending, transient local failure and permanent non-match. Map transient failures to Common Outcome::RetryIn. Restore unsaved in-memory mutations before deduplication or save them durably on retry. Do not retry the whole event after durable handoff to file_pending. Preserve explicit command error responses separately.
- **Dependencies and risks.** 5. Ledger retries are bounded, so report exhaustion privately. Guard rate counters, event tombstones and stale edits.
- **Tests and acceptance.** Use inbound_tests::plenum_bot_with_ledger, inject local failures for original, edit and withdrawal and restart before retry. A recovered event applies once, permanent refusals do not loop and no automatic room reply is sent.
- **Commit** `fix: acknowledge minutes events only after durable intake`

### 6. Keep requested commands useful

- **Objective and motivation.** Residents still need wiki access, correction mechanisms and clear disclosure instructions.
- **Changes.** src/commands.rs parse_for, engine.rs answer/help, meetings.rs list/request_close/set_publication, settings.rs, plenum_settings.rs, protocol.rs publication_text/overview_text, chat_flow.rs template_command/take_command/move_minutes, main.rs answer_command. Return page access instead of templates. Preserve !minutes capture and privacy permissions. Add the date/key-scoped read-only show path in DESIGN with link-only fallback. Only enable full human-topic display if agreed and demonstrably isolated. Remove references to automatic results, setting notifications and threads. Retire messages/reminder overrides without deleting their history.
- **Dependencies and risks.** 4–5a. New syntax can collide with keys or multiline text. No raw wiki dump, no result request path. Keep audience warnings where people can see them before filing.
- **Tests and acceptance.** Explicit commands get at most one short requested meeting answer, except intentional requested source display. No secondary room copy. Negative tests for shared rooms, wrong room, confidential, link, closed-page selection, private collection mismatch, ambiguous date, withdrawals, parser help and malformed inputs. Old messages=all cannot reopen traffic.
- **Commit** `feat: keep minutes available on request under the quiet policy`

## Phase B | Preserve and classify source material

### 7. Protect association and source integrity

- **Objective and motivation.** Silent operation magnifies wrong-page filings and undetected omissions.
- **Changes.** In minutes.rs day_in/meeting_for and chat_flow.rs place/take use original message time, distinguish invalid or conflicting dates from no date, queue ambiguous automatic associations for explicit resolution. Keep intentional day-only filing. Preserve original timestamp for newly recognized edits in main.rs on_edit. Guard calendar UID transfer and all filing references in meetings.rs follow_calendar. Replace former::fingerprint in take with exact content comparison after minimal transport normalization. Keep former template recognition separate.
- **Dependencies and risks.** 1, 5–6. Do not fold opposing emoji, signs, separators or decimal commas. Preserve event replay protection. Repeated events must not exhaust the daily cap. Do not auto-join unrelated follow-ups.
- **Tests and acceptance.** Differentiate 1,5/15 and ✅/❌. Test two meetings/day, same day UID change, local midnight, future title, old date, replay after downtime, ambiguous shared room, explicit correction and no calendar. No silent wrong target or second page for a retry.
- **Commit** `fix: preserve minutes identity across delayed delivery and calendar changes`

### 8. Separate faithful transport from parsing

- **Objective and motivation.** Preserve all meaningful minutes even if no decisions are recognized.
- **Changes.** src/html.rs minutes_source, minutes.rs page_lines/message_body/to_wiki/section_body, merge.rs and chat_flow.rs sync_section/section_reading. Compare meaningful ordered content in both bodies, escape literal control lines, preserve paragraphs, nested lists, conditions and quotes, and map imported spans on read-back. Keep human-authoritative edits, undo and redaction. Resolve privacy exception in DESIGN before broadening attendance import. Baseline pre-change line pairs, no automatic rewriting of historical text.
- **Dependencies and risks.** 7. Outline may serialize spaces or list markers differently. Plain four-space text must stay distinguishable from authored code and retain its D21 grouping after re-read. Conflict resolution must preserve manual lines.
- **Tests and acceptance.** Matrix text and HTML → Outline representation → re-read → no-op edit. No missing content beyond explicitly documented privacy/transport rules. Subsequent edit touches only intended lines. Include lost responses and old pairs. Block release on actual Outline mismatch.
- **Commit** `fix: preserve source meaning through minutes import and edits`

### 9. Add a strict decision projection

- **Objective and motivation.** Avoid broadening automatic task, list and carry semantics to solve a narrower summary problem.
- **Changes.** Extend src/record.rs units with scoped provenance and add a focused summary module near record.rs. Reuse label and marker recognition with stricter evidence. Add explicit context vetoes and source span tracking, bounded empty-approval child handling, conservative rejection/consensus classification, deduplication and conflict rules in DESIGN. No write path. Leave `Record::to_read` and `protocol::extract` legacy consumers intact.
- **Dependencies and risks.** 1, 8. A marker alone can be misleading. Fail closed on ambiguous scope or part boundaries. Avoid quadratic processing for long pastes.
- **Tests and acceptance.** Every D case and synthetic pair in EXAMPLES across body, HTML and wiki. Two groups, five clauses. Zero from D20 or D30. Same input yields identical output, no rank/marker-only upgrades. Existing task/agenda tests remain green.
- **Commit** `feat: derive scoped decisions from explicit outcomes only`

## Phase C | Managed wiki results

### 10. Add per-plenum configuration and pure rendering

- **Objective and motivation.** Independent opt-in with no extra room knobs.
- **Changes.** src/config.rs PagesPlenumConfig, resolved Plenum and plenums(), config.example.toml, src/page.rs, protocol.rs template renderer, former.rs. Accept boolean decision_summary only at [pages.plenum.<key>], false by default. Render escaped signed wiki result or absence from 9. Reuse the existing date header outside the section in minutes.rs day_page_text for new day filings. Remove result promise in new default pages, retain compatible recognition of older markers. Ensure source partition excludes all managed notices from every reader. Keep customized templates intact.
- **Dependencies and risks.** 9. Extend test constructors. Preserve TOPIC_MARKER and test insert_section fallback. Template text changes require reviewing former.rs fingerprints.
- **Tests and acceptance.** Missing table, missing entry, true/false, true for a kitchen independently, invalid type/key. No visible empty placeholder. No markup injection or live mentions. Parsing the summary plus source returns exactly the source decision set, never self-generated data.
- **Commit** `feat: configure and render wiki decisions per plenum`

### 11. Implement a guarded wiki writer

- **Objective and motivation.** Resolve first insertion, replacement, removal and crash recovery without overwriting residents.
- **Changes.** src/state.rs defaulted ownership and pending record, page.rs range helpers, engine/close.rs or a focused engine submodule, outline.rs Wiki::patch. Register exact top header on new-page read-back. Implement DESIGN transition table, fresh source check, persist intent, exact unique patch, read-back confirmation, ambiguous outcome recovery and manual suspension. Make the writer independently testable before connecting it.
- **Dependencies and risks.** 8–10. No wholesale replace, no fuzzy stamp for ownership. Simulate Outline escaping, stale first-match patches and false patch results. Verify no hidden dependence on Matrix publication state.
- **Tests and acceptance.** One owned notice maximum. No-op reconciliation makes zero writes. Manual modification/removal, duplicate title, wrong collection, malformed notice, code sample, missing anchor or state loss never trigger overwrites. Failure at each save/API boundary converges or suspends explicitly.
- **Commit** `feat: reconcile owned wiki results with verified range patches`

### 12. Connect close and every change path

- **Objective and motivation.** A first decision may arrive long after a blank close. Existing follow comparison cannot see every input.
- **Changes.** Replace old result_box_full/refresh_box writes in engine/close.rs, chat_flow.rs file/apply/check_sections, follow.rs follow_page and engine.rs tick with the same reconciliation logic. Keep source polling independent of the existing `applied` short circuit. Mark affected pages dirty after both sides of a move, withdrawal and restored imports. Use one-hour stability for follow-up edits and confirmed unscheduled day filings. Test both sides of an explicit move from a day page to a scheduled meeting. Reconcile config transitions including true → false → true. Persist pending work before marking a close complete.
- **Dependencies and risks.** 11. Retain list and task checks, prevent a failed summary from blocking archive, and avoid reprocessing generated or stale chat data.
- **Tests and acceptance.** Wiki-only, chat-only, mixed, adopted, withdrawn, no decisions → one → none → new, toggle without source change, edit reverted within an hour. No stale box after convergence, no duplicate index entries caused by summary updates and zero new room traffic.
- **Commit** `feat: update wiki decisions after closure and source changes`

### 13. Cover edits outside active follow windows

- **Objective and motivation.** The requirement has no 30-day expiry.
- **Changes.** state.rs prune and compact managed-page index, engine.rs tick and follow.rs budgeted older-page scan. Keep only ownership/check metadata for old pages. Reuse active reads, persist cursor, back off failing pages, avoid delaying starts and recalculate from current page only after eviction. Include disabled or empty pages for later enablement. Provide separate read-only legacy eligibility report, no automatic adoption by heading.
- **Dependencies and risks.** 12. Measure added reads, state size, lock contention and polling latency. Do not scan unrelated collections or preserve original message text indefinitely.
- **Tests and acceptance.** Advance beyond 30 days and 60 meetings, restart, edit first page, verify convergence within a full healthy scan plus stability and next scan. A broken page cannot starve others. Disabled pages incur no idle content reads after cleanup. Lost ownership suspends.
- **Commit** `fix: follow managed wiki results beyond meeting retention`

## Phase D | Compatibility and verification

### 14. Prepare matching infrastructure configuration

- **Objective and motivation.** Activate house only when a compatible binary exists.
- **Changes.** Later authorized Infra work only. Read its AGENTS.md first. Extend `stacks/matrix-bots/secrets/plenum-bot.config.toml.j2` per-key loop, `scripts/validate.py::check_plenums` plenum checks, `tests/test_house_templates.py` and `tests/test_validate.py`. Prepare the DESIGN example for `inventories/production/group_vars/all/matrix.yml` as a separate reviewed change paired with a compatible image. Do not modify real inventory as part of this review. Update docs/PLENUM.md, docs/BOTS.md and affected room descriptions.
- **Dependencies and risks.** 10–13. Old config structs deny unknown fields. Verify rendered TOML with the actual new parser. No unrelated membership, publication or secret changes.
- **Tests and acceptance.** Synthetic render shows only house true and four false by omission. Explicit false round-trips. Unknown plenum or string boolean fails validation. Removing the field yields previous schema. Do not activate configuration alone.
- **Commit** `feat: render per-plenum wiki summary policy in bot configuration`

### 15. Final compatibility, documentation and release gate

- **Objective and motivation.** Existing docs and tests explicitly promise now-forbidden output.
- **Changes.** README.md, docs/CHAT-MINUTES.md, docs/PLENUM-PAGES.md, add a superseding ADR referencing 0001, reconcile config examples and user copy. Document historical room posts, no cleanup, archive privacy, support and rollback. Add disposable Outline tests in src/outline.rs and Matrix event assertions in main.rs/inbound_tests.rs. Preserve historic handoff as history.
- **Dependencies and risks.** 1–14. Only local disposable services with synthetic records in a future implementation task. No production token, Matrix traffic to residents or deployment. Upgrade on sanitized old-state copies, include mixed-generation and partial-save recovery.
- **Tests and acceptance.** Complete matrix below, locked build, format, clippy, unit and mock tests, actual isolated Outline round trips, offline client rendering review. Block release on unsafe patching, unsolicited sends, unresolved schema incompatibility or lost clauses. Document limitations. Rollback must not revive previous notifications.
- **Commit** `test: verify quiet plenum lifecycle and document migration`

## Test specification

Use existing Rust tests, fixture conventions and fake time. Future fixture tree under `src/record/fixtures/cases/house-dec-block/`

| File | Contract |
|---|---|
| body.txt | Preserve spaces, blank lines, multilingual mistakes, labels and markers |
| message.json, edit.json | Synthetic original, m.replace, m.new_content, relation/thread data and optional HTML |
| wiki.md, wiki-after.md | Canonical Outline input and manual edit, with actual template boundaries |
| expected.json | Meeting key/date, eligible parts, decision kind, exact clauses and source line IDs, explicit exclusions and rejection reasons, tasks and postponed oracles |
| summary.md, start.json | Golden exact wiki span and serialized Matrix content. Absence expressed in expected.json |
| trace.json | Optional ordered events, clock changes, restarts and injected write failures |

Use symbolic residents, invented rooms, example.org links, synthetic timestamps and amounts preserving formats. Keep D21 indentation and mixed vocabulary. Replace biographical context, identities, rare combinations, mention targets, private URLs and IDs consistently across representations. Keep a synthetic same-date case for date parsing. Never check in logs, exported production pages or private state. New fixtures should require only a directory and an expectation file for the applicable representations. Review golden changes manually.

| Suite | Minimum assertions |
|---|---|
| Unit | is_minutes thresholds, month and year rollover, gap/fold, header escaping, inline and section polarity, boundary spans, veto before marker, duplicate key, ownership transitions |
| Config cross-product | All five registry keys, missing and explicit switches, both from_chat values, legacy all/quiet, zero/nonzero lead and nudge, pin/template both ways, all publication modes and inherited restrictions. Full cross-product for pure policy functions, representative flows plus every high-risk pair in Engine |
| End-to-end mock | Real dispatch through inbound_tests::Bench and fake wiki. New Matrix message, edit, redaction, wiki-only, mixed, day-only, two rooms and unrelated text. Zero automatic events outside start including message edits, reactions and pin state. Separate assertions for requested answers/admin DMs |
| Failure injection | Before/after persistence, lost create/patch/send ACK, stale calendar, network timeout, rate limit, 401/403/404/5xx, delayed original, equal timestamps, offline restart, late decryption, pagination, empty restored calendar. One UUID/page and one accepted start at most. A pending action converges or shows a specific blocked reason |
| Wiki safety | Copied and truncated markers, multiple matching spans, manual box edit/delete, no marker, custom template, archived/restored, simultaneous user save, imports edited in both places. Outside verified span compare exact fake bytes and real Outline semantic text/order, including punctuation and links |
| Bounded generative tests | Extend existing deterministic randomized loops before adding a framework. Mutate harmless spaces/markers/line endings, inject quoted decisions, duplicate delivery and interleave merge edits. No new positive from excluded context, no loss of human-only lines, no panic, second reconciliation is a no-op. Include large and deep inputs |
| Upgrade | Sanitized legacy JSON including close in progress, reminder attempted, pending thread, published summary, manual older box and old settings. No retroactive send, no deletion, no manufactured publication. Test rollback schema offline |

For normal operation assert exactly one **accepted** start and separately verify identical retry keys. For content assertions require equality with ordered expected decisions, not substring presence. An empty result means no title, placeholder, empty notice or “nothing written”. Repeat no-change checks after a restart. Tests proving unrelated wiki behavior must remain even when obsolete send expectations are removed.

## Optional independent work

- **Storage consolidation.** If crash tests expose irreconcilable generation splits, evaluate a small journal or transaction in src/state.rs using Common persistence. Depends on step 15 evidence. Risk is private-state migration. Require recovery at every injected interruption and no extra retained text. Suggested commit `fix: reconcile interrupted plenum state generations`.
- **Performance.** Only if measured start latency requires it, isolate slow wiki reads from the engine lock with version checks in engine.rs and follow.rs. Risk is stale writes. Use the same race suite plus simultaneous slow rooms, require timely unaffected starts and no regression of manual ownership. Suggested commit `perf: bound wiki work ahead of meeting starts`.
- **Historical decisions.** Review differences between strict summary and legacy decision history in protocol.rs and chat_flow.rs before considering a separate list policy. Depends on anonymized evidence and owner approval. Risk is changing historic meaning. Require dry-run diff fixtures, no bulk updates and separate acceptance. Suggested commit `test: document differences between result and decision history`.

## Critical review and changes to the proposal

| Challenge | Resolution carried into this plan |
|---|---|
| Can quiet plus one override solve it? | No. Link is unconditional in quiet and direct Chat effects bypass sends. Test the transport, retire those call sites |
| Does removing a receipt remove functionality? | It can erase conflict details and kitchen disclosure. Keep protected review state, help and requested corrections before release |
| Is the new parser too large? | Reuse record events. Isolate strict evidence from general Read, avoid a second document model. Do not equate any four-space block with approval |
| Would a signed box alone protect manual work? | No. Require exact read-back, unique context, manual suspension and pending intent. Verify even deletion and restart. A check plus patch cannot guarantee atomicity |
| Does an empty meeting remain empty forever? | Keep managed empty position and support first late insertion. A manual deletion is different from bot-confirmed removal |
| Can a summary read itself or change the index? | Exclude generated spans before every reader. Test at least two passes and a cold restart |
| Is long-term polling justified? | A finite watch misses edits. Keep only a compact index and bounded scan, no new daemon. Check both retention limits and latency |
| Can all old behavior be preserved? | Automatic wiki broadcasts and old post edits are incompatible. Preserve source access explicitly and document the intentional retirement. Keep unrelated membership, privacy, calendar and wiki work |
| Are the acceptance criteria measurable? | Check exact event traces, serialized HTML/body, D00–D40 ordered clauses and exclusions, source diffs, restart and outage outcomes. No unsupported accuracy or distributed delivery claims |
