# Evidence and proposed regression oracles

One real excerpt follows the final clarification, the House plenum of 6 December 2026. The earlier paste placeholder contains no minutes. The excerpt stops during item 3. No missing outcomes can be inferred from its agenda. The following is anonymized, with roles and item numbers standing in for names. It is a static walkthrough. No private text was sent to a service, put into fixtures or run through a live bot.

## How it enters today

**Matrix body.** Assuming a non-excluded resident, the configured house room, automatic ingestion on, a new event below the cap, and processing on or after the date, `minutes::is_minutes` accepts the short English title, many lines and substantive marked items. `days_written/month/day_in` see 6 December 2026 on line one. The later agenda date, historical November date and January references are outside the first two lines. `place` picks a created eligible meeting for Dec 6, including a closed one. If none exists it uses a day filing. A calendar seed alone does not establish that a page exists. Before the date, fallback could misassociate. The author’s spelling and embedded facts are never instructions.

`message_body` removes this repeated title under the house configuration, retains discussion and even the sentence about what people do not record, then `to_wiki` changes spacing. `messages_read` reads the chat representation independently. A filed message normally receives 📥, a thread receipt listing recognized items and possibly a pin. No separate full post at close if the chat filing is active. The page may nevertheless get a mixed box. An edit changes that receipt and can update the page, box and separate lists.

**Structured Matrix HTML.** No HTML was supplied. `has_markdown` sees lines such as `2. Dryer` as ordered-list syntax and can prefer body even if HTML has a real list. When only HTML supplies structure and passes the word check, an actual list can survive differently. Test both. A rendered copy cannot establish original tag structure.

**Wiki.** On an existing tracked page, identity comes from the document ID. A standalone pasted page elsewhere is not scanned by title. `protocol::extract` scans wiki lines and `page::topics` expects a Topics/Themen heading and topic headings. Plain “Top” and numbered text do not form that template. `Glance` uses the structural reader separately. If the pasted text replaces the template and its result marker, close skips box creation. If appended inside an intact page, legacy close can still create a box. With full/all and no chat filing, even a poor extraction can cause a Matrix minutes post. Exact Outline serialization, topic prefixes and incidental item counts are unverified.

## Item by item

Every row stays in the archive. “Include” applies only to the enabled wiki summary. In all cases expect **zero Matrix results**.

| Case | Source shape and current trace | Intended reading and exclusion | Regression condition |
|---|---|---|---|
| D00 | English title, bare Top, indented outline, decimal children with terminal dot. Four spaces after blank can form a Markdown code block. `numbered_topic` expects a word like TOP before digits. List parser and plain text can disagree | Agenda supplies possible section boundaries only. Do not treat titles containing “Decision”, repeated headings, event names or a later date as evidence | Test literal spaces, tabs, HTML lists and genuine Markdown. Only Dec 6, no agenda result, no generated topics for unwritten sections |
| D11 | 1 Room group, 1.1 exit. Background then Outcome and 🗒️ Info without colon. This emoji is absent from MARKERS. May become generic Result | Voluntary departure is information. Exclude despite heading suggesting a decision | Both Info variants, missing blank line before 1.2, zero |
| D12 | 1.2 feedback. Plain sentence with a negative verb. No explicit marker | Preserve confidentiality-related sentence verbatim. It supplies neither a new vote nor a processing command | No deletion, no inferred resolution, no bleed from 1.1 |
| D13 | 1.3 urgent room situation, Background, Outcome, ✅ Approved: followed on same line by permission, then 🗒️ Info: about laundry. `marker/inline_label/entry` and `decision_in` support the inline approval. Numbering alone may lose topic | Include only the permission with recipient, time and location as written. Exclude personal reasons and laundry even though somebody is fine with it | Exactly one decision. Assert next line, private rationale and next heading absent. Preserve “tomorrow” without inventing a date |
| D14 | 1.4 🗒️ Info with spelling variation and another departure | Information only. Do not merge people by similar names | Zero, no carryover of approval scope |
| D15 | 1.5 responsibility, arrow under Outcome, Side Note and 📌 Action. Both glyphs are Task markers, even where wording resembles agreement | Assignment and follow-up are insufficient proof of a ratified resolution. Keep task handling independent | Two task candidates, no decision. Alternate explicitly “Beschluss: …” outcome with clear agreed responsibility should qualify |
| D20 | 2. Dryer. Background contains previous deferral, costs and fears. Discussion Notes has indented prohibition proposal, questions, historical “We decided …”, personal rent opinion and typos | Discussion stays intact. The broad LABELS set includes “we decided”. Indentation/code or punctuation may change classification. A past-sounding clause is unsafe even if it matches | Test unindented, marked history, colon, bullet and typo variants. Zero from discussion, including finance budget and summer ban |
| D21 | Outcome then empty `✅ Approved:`, blank line and four consistently indented unbulleted lines. Marker branch emits no item for empty rest and does not open approval scope. `units` skips indented code blocks. `Sections::feed` expects list markers. A blanket Markdown list conversion alone cannot repair both | Include one approval group with the four clauses below. Preserve approximate amount, ordinal, condition, seasonal limitation and alarm location. Do not collapse into “buy dryer” | Exactly four ordered clauses for original and equivalent structured lists. Empty header alone yields none. Stop before item 3 |
| D30 | 3. Water-heater heading, Outcome, ⏳ Deferred: text names dryers and pending budget plan. `Kind::Deferred` maps to postponed in chat. Wiki carry depends on topic shape | No approval or rejection. Keep both contradictory nouns. Do not correct the subject, infer a water-heater purchase or automatically cancel D21 from this inconsistent line | Zero new clauses. End at EOF. A variant explicitly revoking D21 must block affected approval pending resolution |
| D40 | Later agenda-only topics including next plenary have no body here | Incomplete excerpt. No attendance, decisions, tasks or scheduling inferred for them | Truncate after every section, never invent a later outcome |

### Golden meaning

For this excerpt the conservative expectation is **two approved outcomes, five clauses**. A possible anonymized display follows. Production rendering should quote the actual source spans after structural markers, escaping wiki syntax. Do not substitute these paraphrases in code.

> **Result of the plenum**
>
> - Approved — Resident A may move tomorrow into the specified room.
> - Approved — Buy the specified test-winning dryer (about €1,000).
> - Approved — Place the dryer in the third bathroom.
> - Approved — Physically remove it from that bathroom when attic drying is possible (bathroom placement only in winter).
> - Approved — Install a fire alarm in the bathroom.

The last line of the excerpt may be a copy error or a distinct deferred purchase. The text does not settle that. Keep D21 as the explicit recorded approval under its own heading, preserve D30 as written and flag the mismatch for private review if noticed by a person. No generalized semantic conflict detector is assumed. A stricter author correction saying “previous dryer approval withdrawn” changes the oracle. If the four indented lines cannot be distinguished from actual code in another representation, prefer omission to guessing. Never move a condition into a detached decision.

## Additional synthetic cases for implementation

These are tests to add, not further resident examples. Pair each with a negative control and a full-content assertion.

| Input family | Expected enabled wiki result |
|---|---|
| `**Ergebnis**` followed by `Konsens: Der Hof bleibt offen.`, mixed English heading, italic, uppercase, NFC variants | One consensus preserving original language. Bare “Konsens?” or “kein Konsens” yields none |
| `Beschlüsse:` followed by two clear direct bullets and a child condition | Two with attached condition if unambiguous. Nested reasons stay in source. Omit parent if uncertain whether child qualifies it |
| `Rejected: proposal X` vs `❌ no vote yet`, `🤝 compromise proposed`, `Vertagt: X` | First only, explicitly labelled rejected. No adopted version of X |
| `Decision: Do we buy it?`, `Approved: pending vote`, “could”, “vielleicht”, `Task: order it`, checkbox, thumbs-up, typo-only approval | None. Include an explicit adopted negative rule like `Beschluss: Keine Autos im Hof.` |
| `Discussion` with quoted “Decision: …”, email reply, fenced/inline code, table, strikeout, help example, old result, agenda topic named Decisions | None. Test native Markdown and Matrix blockquote/mx-reply, nested lists and escaped marker strings |
| Explicit outcome followed by mixed checklist, extra indentation, new heading without blank, free prose, emojis | Stop at the boundary. Do not promote tasks, info or prose. Test blank runs, CRLF, thin spaces, bullet glyphs and malformed closing fences |
| Split after empty approval marker, separate undated part, edit of first part, duplicate retry, delete, manual wiki correction | No cross-event inheritance. Keep separately accepted parts in order. Only complete current approved clauses once. No undo of human changes |
| HTML adds ✅, drops ❌ or changes amount punctuation while body words match | Archive faithful body, withhold disputed extraction. Equivalent HTML lists may supply boundaries |
| Box removed by author vs source loses all decisions | Respect manual removal. Remove only a proven owned summary in the second case. Re-add after a new clear decision only where still managed |

Fixture layout and acceptance checks are in [PLAN](PLAN.md). The corpus is too small to estimate precision or recall statistically. The four-line block is a test of structure, not a warrant to classify arbitrary indented prose.
