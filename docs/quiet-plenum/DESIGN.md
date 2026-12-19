# Target behavior and design

> Written before the implementation (2026-12-19). What was built: [IMPLEMENTATION.md](IMPLEMENTATION.md).

## Contract and scope

The final clarification supersedes the earlier suggestion of configurable Matrix results. For every configured plenum, prepare the wiki silently, send exactly one compact public event at a normal meeting's start, process full minutes silently and update the wiki after close. Generate **Result of the plenum** only on the wiki, enabled per plenum, initially house only. With no reliable decisions omit the section. Human text remains independent. These are requirements. Timing tolerances, ownership mechanism, rejection policy, privacy exceptions and compatibility choices below are recommendations.

### Public effect policy

| Operation | Automatic Matrix effect | Work that must survive |
|---|---|---|
| Prepare, move, restore, cancel | None | Calendar tracking, page, wiki template and pins, retitle, topic carry |
| Actual start | One linked title where disclosure allowed | Resolve the specific occurrence's page |
| Take, edit, move, withdraw, retry, merge | None, including no reaction, pin, reply or edit | Import, conflict handling and manual ownership |
| Close or follow | None even for legacy full publications | Lists, tasks, topics, source following and optional wiki summary |
| Admin changes settings elsewhere or failure | No room copy | Private response, health/status |
| Explicit command | Requested answer only | Existing authorization and purpose. No automatic follow-ups |
| Membership, account handover, security | Outside meeting lifecycle | Preserve existing restricted flows |

Prefer a small dedicated `Chat::start` accepting a structured value and stable transaction, implemented by MatrixChat and recorded by FakeChat. Remove automatic send sites from scheduling, filing, settings and following. Keep the command response path separate. During migration, close all old Notice paths including Link. A flag inside `sends` alone cannot block direct sends. Do not stub successful sends, manufacture event IDs or write “published” markers. Keep legacy state readable without scheduling edits, pin cleanup or redactions. Preserve unrelated admin and membership methods. Count effects at both fake and serialized SDK boundaries.

### What clients receive

Example event content before encryption, with illustrative URL

```json
{
  "msgtype": "m.text",
  "body": "⏰ House plenum starts at 19:00. https://wiki.example.org/doc/house-plenum-2026-12-06",
  "format": "org.matrix.custom.html",
  "formatted_body": "⏰ <strong><a href=\"https://wiki.example.org/doc/house-plenum-2026-12-06\">House plenum</a></strong> starts at 19:00.",
  "m.mentions": {}
}
```

Use Common `Message::html(plain, html).quiet()`, check final JSON including empty mentions and send with a stored key. Use a single-line name and local HH:MM. Escape name and attribute via Common format::html_escape, verify quotes, validate the resolved URL against configured public wiki origin and expected document path. Reject controls, credentials and foreign/unsafe schemes. Avoid trusting interpolated Markdown. A separate “Meeting notes” anchor would clarify purpose but adds a second phrase on narrow screens. The linked title fits the selected design. Plain clients need a usable URL, once after a space. No extra paragraph, preview payload, room mention, reply or HTML-visible raw URL. A client may still generate a card. Do not obfuscate links or assume a universal suppression field. Exercise Element X on Android/iOS, Element Web and a plain fallback, optionally FluffyChat/Cinny based on Infra docs/MATRIXRTC.md. Client usage and preview behavior require local confirmation.

Preserve Publication::Confidential and inherited restrictions. Recommend the same start with bold **unlinked** name and no URL in either body. This exception requires owner confirmation before relaxing any confidentiality promise. For an ordinary page whose URL is missing or unsafe, repair/reload within the window, then skip and report privately. Never silently substitute a previous page or generic wiki home. A later confidentiality change cannot recall a disclosed link.

### Time and identity

- Use local calendar start converted once through MeetingKey::start. Display the resolved local time, including gap adjustment. At 19:00 the healthy ticker sends on the first due tick, never at 18:30. Recheck real clock after slow preparation before sending. Bound recovery to [start, min(end, start + 5 minutes)), with no new user setting. Use “started at” on a later minute. Keep retries within remaining time with Common send::post_with and Retry::within. Already accepted network sends may arrive later.
- Require a current confirmed occurrence, prepared live document with expected collection, correct joined room and open, non-cancelled, non-skipped meeting. Refresh stale calendar before trusting it (older than its configured read interval plus one tick). Avoid dispatch on a missing occurrence even if follow_calendar no longer cancels after start. If two retained IDs for one plenum point to the same instant, suppress ambiguity for review. Different plenums remain independent.
- Add a defaulted start step to Meeting, separate from historical announce/remind, with transaction, binding (room, document, scheduled instant) and outcome. Persist intent before send, save returned event ID on success. Persist one transaction using Step::txn per plenum/document UUID and bind it to the room. Keep the exact start payload for any unresolved attempt. Keep it through calendar ID reassignment. Never reset a sent step on move/return. Before any attempt a move simply reschedules. After uncertain delivery retry only the same payload and binding within the window. If changed or expired, do not resend to a new binding. Classify as uncertain. Never send a second start after a known success.
- For existing serialized meetings distinguish absent field from new pending. On upgrade suppress past/in-progress meetings and old in-flight reminder transactions. For future meetings preserve a known old reminder as consumed to avoid a double notice. Use a defaulted state schema version for a one-time migration so a restart during a new pending delivery does not classify it as a legacy meeting. Old quiet can mark remind.done with no transaction, which is not delivery. A preparation Link alone does not consume a future start. Never derive new delivery from a room setting change. Save migration before ticking. Preserve old event references as history.
- Exactly one is the healthy lifecycle invariant. Faults can produce zero or uncertain delivery. Neither send retries nor a local lock can guarantee distributed exactly-once across lost state or session replacement. Prioritize no late duplicates. Do not introduce a second scheduler or messaging queue.

## Public commands and reverse synchronization

The current wiki → Matrix capability posts a projection of wiki minutes at close, falls back to a summary, mentions people, pins and edits later. Even silent edits are public writes. These effects conflict directly with the new lifecycle. Disable automatic publishing and retire live edits of old posts deliberately. Document the behavior change. Continue wiki polling and change reconciliation, including updates from manual edits of imported minutes. A resident's own Matrix event remains theirs.

Preserve access on demand. Keep `!plenum` lookup. Recommend `!minutes show [key] [day]` as a read-only request for the latest closed or uniquely specified meeting in its configured room. Use existing key/date parsing, fresh doc read, collection check and effective publication. Link returns the page, confidential returns only “Available in the wiki for authorized readers.” Full offers actual minutes on explicit request only, **never** the generated box, a decisions extract or summary fallback. Reuse safe topic rendering from minutes_message only for shareable, human-written topic text, preserve withheld-task protections, no new mentions, no standalone copied result sections. For chat-origin, unsupported layout, ambiguous filtering, oversized text or any uncertainty return the permitted source link only. Do not dump raw page text. For an ambiguous date ask for disambiguation, no guessed disclosure. Keep existing projection code isolated until this successor is tested. No background edits of requested replies. The owner should confirm whether link-only retrieval suffices for full rooms. Link-only is the safe interim response.

`!minutes template` returns the allowed wiki link or confidentiality hint. Never send a template into Matrix. `!minutes done` acknowledges scheduling only. A successful explicit file, move or undo gets one short answer, including pending status where applicable. Remove “see its thread” dependencies. `!top` remains explicit, 📌 still adds a topic without reply. Update help, overview, settings, wiki examples and visible kitchen audience guidance before removing receipts. Commands must not permit general automatic results to return.

## One new configuration field

Extend `config.rs::PagesPlenumConfig` with `decision_summary: bool` default false, resolved by `plenums` onto Plenum. Reuse key validation. Do not infer this from English names, access, room or publication. No global, per-occurrence or room override needed. Existing per-occurrence publication continues to constrain links and requested content. A confidential wiki keeps existing ACLs. The summary switch does not govern lists, synchronization, templates or close.

Proposed Infra fragment under `matrix_bots.plenum-bot.plenum`, merging with existing values

```yaml
pages:
  page_after_days: 1
  plenums:
    house:
      decision_summary: true
minutes:
  from_chat: true
```

Expected TOML excerpt

```toml
[pages]
page_after_days = 1

[pages.plenum.house]
decision_summary = true

[minutes]
from_chat = true
```

Kitchen keys and finance are omitted and resolve false. An explicit false must render false. Default false also when the whole table is absent. Update Jinja's `pb.pages.plenums` loop and Infra validation, reject unknown target and non-booleans. [pages.plenum.*] denies unknown fields on old binaries. Pair the new image and config in a later authorized release. Never send this field to an old image. Load old all/quiet, remind_minutes, nudge_days, pin, template and persisted messages/reminder overrides for compatibility, but make them inert for public output. Do not silently reinterpret reminder as preparation time. Reject new changes to obsolete settings with a clear explanation. Keep page_after/page_days and wait_days functional. Update display strings including `publication_text` and all old-page guidance.

## Two independent paths from the same source

### Archive

Use the existing filing and three-way merge. Never serialize Record back into the wiki. Preserve unknown paragraphs, spelling, discussion, contradictions, amounts, quotes and list hierarchy. Keep a single readable copy, retaining source event/time and part boundaries. Escape copied control lines as inert literal text instead of dropping substantive lines or treating them as page structure. Preserve meaningful rules and headings using verified Outline-safe representations. Exact repeated title may be represented by the page title if equivalent. Separate genuine Matrix fallback from authored quotes. Keep author-written wiki content outside owned spans untouched.

Existing exclusion of attendance/facilitation/author lines is a privacy rule in docs/CHAT-MINUTES.md and section 13 of docs/PLENUM-PAGES.md. It conflicts with literal full import. Do not expand personal data exposure without explicit direction, especially for house-readable kitchens. Retain the existing exception pending confirmation and make it visible in guidance. Do not strip such lines from wiki-authored minutes. Exclude them from derived results in all cases. Preserve all substantive minutes regardless of parser success. Do not retain redacted chat text as a second permanent archive.

Prefer body for conflicting representations. Compare ordered tokens and polarity, amounts, dates and meaningful punctuation when borrowing structure from HTML. A bag-of-words test alone admits added “approved” or missing rejection marks. On disagreement keep the readable source, flag ambiguity and suppress disputed clauses. Avoid routing a whole document through a new HTML round-trip. Include malformed HTML, mx-reply, Markdown quotes, inline links and literal notice delimiters in tests. Version any change to line pairing and baseline existing filings without retroactively rewriting them.

### Derived decisions

Use pulldown-cmark events already in record.rs and a small source-aware summary pass. Keep existing Read, task, carry and historical list logic stable. They intentionally serve different needs. Avoid a new full AST, another regex grammar or an LLM. A bounded internal candidate needs source part, line span, topic path, enclosing section, marker/label evidence, outcome kind, verbatim clauses and optional exclusion reason. Derive this before `to_read` loses provenance. Never persist full extra transcripts or log candidate text.

1. Partition the current page by verified regions. Exclude bot help, publication notes, generated and legacy boxes, placeholders, withdrawn imports, examples, quotations, code and metadata. Split active imports from wiki-native text exactly once. For an unchanged imported part use its matched source to recover indentation. For human-edited imports use current section text and its proven boundaries. If boundaries are lost, treat adopted text once as wiki content only where unambiguous. Never add a stale Read to the same page text. Postpone computation while a relevant section write is outstanding.
2. On a derived view normalize line endings, Unicode spaces, variation selectors and label case without changing display spans. Reuse headings, bold/italic labels, typed lists, checkboxes and source breaks. Keep offsets mapped to original lines. Recognize standalone numbered headings like `1.3 Topic` and `2. Dryer` in context, separate the initial Top list from actual sections. A number or a date alone does not create an outcome. Track heading depth and reset at peer topic, new section, list exit or part boundary. Do not carry approval from one message to another.
3. Hard exclusions precede markers. Agenda, background, side notes, discussion, questions, info, participant data, tasks, historical quotes, examples, strikeout and unfilled templates cannot yield a decision merely by containing matching words. An explicit new Outcome/Ergebnis or a structurally independent decision section can end an exclusion. Inline approval in unstructured discussion remains a false-negative by choice. No fuzzy typo alone authorizes inclusion.
4. Require a clear, current commitment with content. Accept exact localized approvals, decisions, consensus and adopted compromises with substantive scope, including direct bullets under explicit Decisions/Beschlüsse. Allow a single ✅ with a clear adopted statement in Outcome, never a bare glyph, checked task or reaction. Generic Result/Outcome opens context only. A formal rejection is a decision to reject, always labelled “Rejected” or “Abgelehnt”. Do not reverse polarity. A cross alone, unaccepted suggestion, postponed vote, pending condition of approval, conflicting signs, question, negated agreement, “none yet” or ambiguous pronoun alone yields nothing. A clear negative rule such as banning parking is distinct from failure to agree. Preserve conditions of an adopted measure.
5. Empty explicit approval plus children is the main new case. Accept a bounded direct list, or the D21 plain-text pattern only within an explicit outcome, after a standalone approval label, with a contiguous consistently indented block of natural-language clauses. Inspect source lines before indented Markdown code is discarded. Never reinterpret fenced, explicitly formatted code, quoted examples, commands or uncertain indentation. A single optional blank separator is fine. End at dedent, heading, new label/marker, meaningful gap or part end. Apply exclusions to each child. Attach dependent qualifiers or withhold the parent if separation changes meaning. Do not split arbitrary sentences on commas or “and”.
6. Preserve document order and source language. Dedupe matching polarity, topic and clause with only typographical whitespace equivalence, keeping numbers, minus signs, currency and negation. Avoid fuzzy merges across people/topics. Suppress direct conflicting duplicate outcomes for the same proposition until clarified. Deterministic matching cannot resolve paraphrases or the author's intended referent. The D30 contradiction remains visible in full minutes.
7. Render one escaped wiki notice with title and one line per selected clause, explicit polarity, minimal topic context when needed. No generated links, mentions, action lists, empty headings, count, fallback or Matrix equivalent. Zero clauses yields absence. Treat result content as untrusted Markdown. Never feed output back into any reader.

[EXAMPLES](EXAMPLES.md) gives the concrete cases. Precision over recall means ambiguous natural language can be missed. Do not report a numerical accuracy rate from one excerpt.

## Wiki ownership and reconciliation

Use one function for close, late filing/edit/withdrawal, page following and configuration changes. Replace both old box writers. Preserve their separation from the decision history and task processing. Failure of this derivative must leave the archive usable and the summary retryable.

**Recommended boundary.** Use the exact top date/header paragraph already produced by the template as the insertion anchor. Record its actual Outline representation on read-back of a new page. Require it to be unique, in the expected top position, outside imported text, notices, code and examples. Compare this header to the expected rendered values before adopting it. If an existing default template must be renewed, require verified original content rather than former::fingerprint alone. Replace the old default RESULT_MARKER promise in newly rendered default pages with no visible placeholder. Keep TOPIC_MARKER. `insert_section` already falls back to the Topics heading. Custom templates without a reliable anchor require review. Do not silently append a result somewhere else.

Use the existing Outline success notice with a short explicit generated signature inside it, e.g.

```text
:::success
**Result of the plenum** · Plenum Bot

- Approved — [escaped source clause]
- Rejected — [escaped proposal]
:::
```

Verify that this survives Outline round trips. No assumption that hidden HTML comments survive. Tie ownership to document ID, recorded anchor, position, exact last read-back box content or strong digest of those exact bytes, and unique well-formed signature. A normalized stamp, title, signature or position by itself is insufficient. Prefer storing digests using an established library over duplicating sensitive text. Include an unambiguous length-framed digest of the non-generated relevant source parts with boundaries and the policy/parser version for change detection. Avoid normalized fingerprints for write permission.

| Observed state | Allowed operation |
|---|---|
| Managed empty position, intact header, no competing box | Empty/disabled stays empty. For a first result patch exact header to itself plus notice |
| One intact owned box | Unchanged desired content does nothing. Changed decisions replace that exact box. Empty/disabled removes only that box, retaining managed empty position |
| Manual edit, removed box without a matching pending removal, moved header, copied marker, duplicate, malformed boundary, manual result heading or unrecognized old box | Suspend writes. Exclude suspect output from input, surface private review, never recreate over an author's removal |
| Deleted, archived, wrong collection or unresolved import | No write. Check again on recovery, do not create a replacement page |

For an empty replacement use an exact contiguous header-plus-box patch back to the header if empty patch text is unsupported. Validate multi-block patches on disposable Outline. Never replace the entire minutes document. Ensure identical rendering does not rewrite on every poll despite Outline escaping. Store desired digest separately from observed digest. Use a strict tested comparison for expected serializer changes at first read-back. If unable to recognize the expected write, suspend ownership rather than adopting arbitrary text.

**Protocol**

1. Read fresh document by ID. Identify all candidate spans before parsing, including prior formats and manual results. Reject overlap, unclosed markers and candidate blocks inside imported text. Scope exclusions to the summary path without altering human bytes. Apply exclusions to lists and topic scanning for generated output too.
2. Compute from current visible minutes after successful import. For follow-up edits use the existing hour of stability. Close can compute immediately. Recheck source and ownership straight before patch. Handle identical desired output as a no-op even if unrelated text changed.
3. Persist a pending operation with document, before/desired fingerprints, source signature and action before mutation. Fail closed if persistence fails. Patch just the verified range. On false, timeout, lost response or restart, read before deciding to retry. If intended output already exists exactly once, adopt verified read-back. If old range is intact recompute. Otherwise suspend. Never blindly retry insertion using an anchor still present in the new text.
4. Verify unique position, unchanged surrounding content and current source. If inputs changed during patch, queue a fresh calculation without rolling back resident edits. Save completion only after verification. Never turn a missed patch into a completed follow. A concurrent insert of an identical earlier anchor between check and first-match patch is a residual race. The current API wrapper offers no compare-and-swap. Test this limit and investigate revision preconditions before claiming stronger guarantees.
5. Keep summary reconciliation independent of `Followed.applied`. Check even when the old decisions/tasks/topics hash is unchanged. Record last desired version and enabled bit. Disabled still reconciles prior managed boxes once, then avoids work. Never renew a deleted manual section from a config toggle.

**Unscheduled imports.** Preserve day-only filing as an archive. There is no calendar start for such a page and no basis for a Matrix event. For an explicitly dated and resolved day-only house filing, use the same summary process after one hour of stability. Reuse the existing day_page_text date header outside the imported section, with the same ownership checks. Withdrawing all imported text must never delete a remaining human contribution. Suppress summary work during disputed association. If later explicitly moved to a scheduled meeting, reconcile both documents.

**Lifetime.** The 30-day watch and 60-meeting pruning cannot meet unrestricted updates. Reuse existing reads during the hot window. For older tracked pages keep a compact per-document index in existing state containing plenum, document, anchor/ownership digests, pending status and last check, without content. Register each newly managed closed page, including empty and disabled ones, before meeting pruning. Round-robin older eligible pages on a bounded budget outside the start-critical path, e.g. one per tick overall, with durable cursor and per-page backoff. Recheck changed candidates after the stability period. Parse current wiki content including identifiable active imported text even after original chat state expires. Use page-visible structure as the durable authority. Require the D21 boundaries to survive a real import/read-back and removal of cached source. If they do not, improve archive representation first. Never infer identity for an unindexed historical document by title. Existing closed legacy pages require separately reviewed adoption. This deliberately does not promise retroactive coverage of forgotten documents. Retiring this index would require an explicit finite update horizon.

**Legacy.** Keep `page::without_box` compatibility. New templates should use the existing former.rs version mechanism only after checking manually customized templates remain untouched. Existing open pages can use a unique original RESULT_MARKER in the expected template position as a one-time migration anchor if provenance and surrounding header are verified. Preserve imported sections below it. A pre-existing box_written normalized stamp is insufficient for automatic destructive adoption. Provide a dry-run inventory of eligible, manual and ambiguous cases before any historical conversion. No wholesale rewrite or historical conversion by default. Keep publication notes as historical facts, never imply a new send.

## Reliability boundaries and alternatives

- Preserve per-event sender checks, explicit dates and role checks. For automatic matches prefer original local send time, reject conflicting/invalid explicit dates and ambiguous multiple candidates instead of silently shifting. Distinguish an intentional day filing from a missing calendar read. Defer association during a stale calendar, keep accepted text pending, and support explicit resolution via existing commands. Do not silently combine ordinary room chatter. Prevent same-day rekey from orphaning filing/pending references. Use exact meaningful source comparison for duplicate text. Keep transaction and event identities separate.
- Distinguish durable intake from downstream completion. On transient local save failure propagate a typed retry through main::on_said, on_edit and redaction to Common Outcome::RetryIn. Roll back unsaved in-memory mutations or force a durable save on replay before treating the same event, timestamp or tombstone as complete. After confirmed pending save the existing file_pending owns retries. Permanent refusals should not loop.
- Keep failed writes pending, reconcile by reading, preserve both sides on conflict and never publish skipped lines. Retain a protected unresolved reference to existing filing data, without extra logs of text. Use status counters and bounded reason codes. Transient failures use existing TickReport/Alive reporting, persistent ambiguous ownership or a blocked import uses a deduplicated actionable alert to authorized operators, no room fallback. Do not mark the entire process unhealthy merely for resident ambiguity. Avoid sending any sensitive detail to unrelated admins. Keep existing private membership notifications unchanged.
- Single engine mutex gives local serialization only. Keep one writer, limit polling costs and measure ticker delay before introducing concurrency. Avoid a database migration unless crash tests expose unrecoverable cross-file dependencies. Keep a summary operation in one state file and derive missing work from the page. A failed minutes save should not be treated as durable intake. Preserve defaulted JSON compatibility and test rollback with sanitized copies. Old binaries can resume noisy output, so rollback requires a quiet-capable build or the bot staying stopped.
- More line regexes are cheap for exact labels but fragile around scope and nesting. Existing deterministic event parsing plus a small scoped projection is enough. An entire new Markdown AST and a canonical bidirectional serializer would introduce two sources of truth and rewrite risks. A strict author-only form would improve certainty but fail the supplied style. An external model would expose private data and add non-determinism. No such dependency is justified.
- Non-goals include automated interpretation of implicit agreement, translation, policy changes to attendance or ACLs, membership redesign, full Matrix transcript mirroring, changing calendar-bot, replacing task/history semantics, PDF revival, mass cleanup, live migration and deployment. The existing separate decision index can differ from the stricter summary. Flag disagreements in tests for a future independent review.
