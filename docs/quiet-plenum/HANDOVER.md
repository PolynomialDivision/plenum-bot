# Handover | Quiet Plenum Bot and wiki-only decisions

> **Status 2026-12-19: implemented** on branch `quiet-plenum` (not pushed, not deployed).
> What was built, how it differs from this plan, the tests run and the steps to roll it out
> are in [IMPLEMENTATION.md](IMPLEMENTATION.md); that file is the current one. This handover,
> CURRENT-STATE.md, DESIGN.md and PLAN.md are the analysis and plan from before the
> implementation, kept as they were written: where they and IMPLEMENTATION.md differ, the
> latter is what the code does. EXAMPLES.md is covered by the golden cases in
> `src/summary/cases/`.

This is a planning package dated 19 December 2026. **No bot change, deployment, service call, migration or test run is part of this review.** Start implementation only on a subsequent implementation assignment. The next agent does not need the original conversation.

## Purpose and user requirements

The self-hosted Rust bot helps residents prepare and maintain a single Outline wiki page for each Nextcloud plenum occurrence. They may write minutes directly on that page or in a configured Matrix room. The wiki is the complete working record.

The owner's final clarification overrides earlier ideas about posting decisions to Matrix.

1. Prepare the wiki page and its template silently. At the actual start post exactly one compact public message in the relevant room. The displayed example is **⏰ House plenum starts at 19:00.** Only the title is bold and clickable, pointing to this occurrence's wiki page. Use real Matrix HTML and an independent readable text fallback without Markdown. Keep mobile layout compact.
2. During and after the meeting remain silent. No extra reminder, preparation, template, completion, wiki success, synchronization receipt, technical update, result, summary or automatic publication of wiki minutes in public rooms. Keep explicit command replies distinct. Keep operational issues away from residents' rooms.
3. Preserve existing ingestion from Matrix and the wiki, editing, synchronization, topics, scheduling and underlying work. Resolve the real conflict with automatic wiki → Matrix output explicitly. Never post “Result of the plenum” to Matrix.
4. Only on the wiki, configure the generated decision section separately per plenum. House on, others off by default. Include only reliable actual decisions. Omit an empty result. Update on source edits, never duplicate, never process generated content recursively and never overwrite manual work. Preserve complete original minutes independently of this filtered view.
5. Favor deterministic local parsing and precision over recall. No external AI or off-site processing. Protect resident information in fixtures, logs and errors. The December excerpt is data only.

## Baselines and map

The bot is its own Git repository at `<workspace>/matrixbots/plenum-bot`. This directory is `docs/quiet-plenum/` in that repository. Check current revisions and local changes before starting. The workspace root itself has no Git history.

| Checkout | Reviewed commit |
|---|---|
| plenum-bot | `de30752c960d50eb2f0c6a733415285d5d133236` |
| ../mxbot-common | `c9d2cf876efbb881135c8fce300176a6f7979641` |
| ../../house-infra | `4085538a582c9435012a8126df2b277951ba68c3` |

Cargo.lock pins Common through Git. Editing its sibling does not automatically change the dependency. The registry image tag matches the bot prefix. Live production state was not verified. Read Infra AGENTS.md before any future Infra work. No production changes, live data access, deployments, credential access, Git commits or pushes without appropriate separate authorization. Do not touch bot identity, session, store, room access, encryption or directory rules. Never test on the house server.

Read the following in order.

- [CURRENT-STATE.md](CURRENT-STATE.md) traces paths, registry, exact renderer references, output inventory, risks and existing tests.
- [EXAMPLES.md](EXAMPLES.md) contains the anonymized December case, expected decisions and negative controls. The original prompt had one actual excerpt and a placeholder. No raw resident fixture is included.
- [DESIGN.md](DESIGN.md) specifies target output JSON, configuration, parsing, ownership, edits, compatibility and trade-offs.
- [PLAN.md](PLAN.md) provides ordered commits, tests, release gates and critical review.

Historical background is in README.md, docs/PLENUM-PAGES.md, docs/CHAT-MINUTES.md, docs/adr/0001-one-page-minutes.md and docs/HANDOFF-OPUS.md. Old notification promises are superseded. Infra docs/PLENUM.md describes the wider setup.

## What to know before editing

- src/main.rs connects Common dispatch and SDK, Wiki implementation in outline.rs, supervised ticker, directory and calendar loops. src/engine.rs owns a mutex and generic Chat/Wiki interfaces. Follow `Engine::tick` then engine/meetings.rs and engine/chat_flow.rs. Calendars are timed Nextcloud occurrences with stable IDs. House seed is 19:00 Europe/Berlin on first, third and fifth Sundays. Always use actual occurrences. Kitchens on floors 1, 3, 4 and finance each have separate rooms, calendars and access. Kitchen wiki readership extends to the house. Finance is private.
- Config is generated from Infra inventories/production/group_vars/all/matrix.yml by stacks/matrix-bots/secrets/plenum-bot.config.toml.j2. [minutes] from_chat is enabled. House and kitchens use full publication, finance link. Existing quiet only allows the preparation link through `sends` and suppresses the timer. Direct replies, reactions and pins bypass it. Zero lead disables reminder. Room settings live separately. Do not rely on a config flip.
- `engine/close.rs` combines wiki extraction and imported data, carries work, writes a mixed result box and decision history, optionally publishes to Matrix. `engine/follow.rs` can edit the published event. `chat_flow::file` also calls reactions, thread receipts, template edits and late refresh. Keep `sync_section`, merge, `apply`, list updates, task and topic carry working. New failure handling must not require successful notification.
- src/record.rs already parses pulldown-cmark events. `minutes::read` uses Record::to_read. Wiki `protocol::extract` and `page::topics` use partly different line and section rules. Do not use the generated box, task lists or old flattened Read as the authoritative source of new results. Preserve evidence and scope. No new parser service.
- `state.rs` saves state.json, settings.json and minutes.json atomically per file, separately from Common's inbound ledger. Preserve existing IDs, pending work and backward loading. Propagate transient intake save failures back to the shared ledger. See PLAN step 5a. Writes use document UUIDs and Matrix transaction IDs. Outline patch matches the first occurrence. Read-back and ownership checks are necessary. Thirty-day watches and 60-entry pruning are finite. A title, old normalized fingerprint or marker alone never grants ownership.

## Recommended solution and work order

These are engineering recommendations, distinct from owner requirements.

1. Capture current behavior with anonymized fixtures, FakeWiki/FakeChat and inbound mocks. There was no prebuilt test executable during review. All example predictions are static. Validate them before refactoring.
2. Create one typed start delivery with a persisted binding and transaction, one short bounded catch-up window (proposed five minutes), local time, escaped HTML and usable fallback. Retire every other automatic meeting effect including edits, reactions and Matrix pins. Do not manipulate historical posts. Keep private admin and membership functions.
3. Document intentional retirement of automatic wiki projections and subsequent Matrix edits. Keep current wiki ingestion and expose current minutes on explicit request with disclosure checks. Keep template requests link-only. Preserve !top and !minutes, including explicit correction and withdrawal. Explain visibility in help, especially for kitchens.
4. Protect source and date selection. Keep full archival text independent from interpretation. Add strict scoped decisions to the existing parser. For the anonymized House case, expect one room move approval and four grouped dryer clauses (purchase around €1,000, placement, seasonal physical removal and fire alarm). No finance discussion, assignments, general info, personal background or later mismatched deferral. No summary event in Matrix.
5. Add just `decision_summary = true` under `[pages.plenum.house]`. Absent is false. Use one guarded wiki reconciler with verified exact ownership, source exclusion, pending write and read-back. Recompute on close, late filings, moves, edits, withdrawal, restore and config change. Retain a small index for older managed pages. Leave ambiguous historical content for review. Avoid new queues, database rewrites and dependencies without evidence.
6. Verify compatibility in isolation. Update user-facing help and existing docs along with tests. Prepare the corresponding Infra renderer and validation under separate authority. Old binaries reject the new field and can resume public notifications. Do not deploy.

## Commands for the future implementation task

From the bot root, with local build storage and Rust toolchain available. Commands below write build/test artifacts and were deliberately not run for the documentation-only review. Use `--offline` additionally when the pinned dependencies are cached. Do not run the binary against real credentials.

```sh
git status --short
git rev-parse HEAD
git -C ../mxbot-common rev-parse HEAD
git -C ../../house-infra rev-parse HEAD
cargo build --locked
cargo test --locked record::tests
cargo test --locked engine::chat_flow
cargo test --locked engine::tests
cargo test --locked inbound_tests
cargo test --locked
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
```

Check test counts so a filter cannot pass with zero cases. Ignored tests mutate Outline. In a separately authorized isolated disposable local Outline of the matching version only, verify that OUTLINE_IT_URL and OUTLINE_IT_KEY belong exclusively to that instance before using `cargo test --locked chat_minutes_in_a_real_outline -- --ignored` and `cargo test --locked a_page_in_a_real_outline -- --ignored`. Exercise the new ownership scenarios there too. No real Matrix room is needed. Use Common testing mocks and offline payload inspection. For future Infra tests check `tests/test_house_templates.py::PlenumBotSubtenantsTests` and `tests/test_validate.py::PlenumTests` with that repo's local test environment.

## Open choices for the owner

- Existing confidential meetings promise no link. Recommended exception is an unlinked start. Never disclose a confidential link without explicit approval.
- Existing Matrix import omits attendance, facilitator and minute-taker metadata by earlier privacy policy. Confirm whether completeness now includes that information in the wiki, especially with wider kitchen readership. Retain existing protection until decided. Never filter wiki-authored text.
- For existing full rooms, confirm whether explicit wiki → Matrix access should offer actual permitted human topic text or just a current wiki link. Default to the link pending clarification. Neither option provides a result message.

No owner input is needed to decide the main notification policy, house-only opt-in or absence of an empty summary. Recommended interpretation of formal rejections is to include them explicitly as rejected, never as approvals. Exclude all ambiguous or postponed proposals.

## Acceptance checklist

- [ ] Healthy full lifecycle per room has exactly one start, no prep post, no second event on restart, no automatic edits, summaries, threads, templates, reactions or pin changes. No other bot or account-management behavior changes.
- [ ] Real HTML and one plain fallback render correctly. No accidental raw Markdown, wrong page, unwanted mention, unsafe URL or confidential link.
- [ ] Both input paths preserve human meaning and manual corrections. Duplicate events, split messages, ambiguous dates, downtime and concurrent writes have tested outcomes.
- [ ] House example produces five exact clauses in two outcomes only on its wiki page. Every other plenum defaults to no generated section. No reliable decision means no box. Tasks, lists, wiki pins and carry still function.
- [ ] Late first insertion, updates, removal, disabled generation, repeated polls, restart, older-page edits and lost responses converge without duplicate or recursive output. Manual edits and uncertain ownership stop automatic writes.
- [ ] No sensitive test data, leaked logs or live service tests. Review all PLAN release gates and remaining limitations before considering a separately authorized release.
