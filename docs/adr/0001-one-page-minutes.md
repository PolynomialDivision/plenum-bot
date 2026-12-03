# ADR 0001: One page per meeting; chat minutes are a section that both sides may change

Status: implemented on branch `one-page-minutes`, not committed, not deployed (2026-12-03).
Supersedes the "copy document" of docs/CHAT-MINUTES.md as of `b320999`.

## The problem

Minutes posted in Matrix produced two Outline documents per meeting, minutes written in
Outline one. The cause was not a bug in the edit handling (edits were followed correctly) but
the design: `write_copy`/`copy_place` made a child document "<page title>: Chat minutes" below
the meeting's page, which the calendar had already made, and linked the two. Besides that:

- a copy a person touched in the wiki was given up for good ("adopted"), so the first typo
  fixed in the wiki ended the sync;
- pages carried attendance and author fields nobody wanted;
- there was no overview at the top of a page that covered chat minutes;
- nothing on a page said whether and when its minutes had gone into Matrix.

## What is required, and what Matrix and Outline allow

One logical record and exactly one visible Outline document per meeting; edits on both sides;
no duplicates in the room; no content lost, no decision or task made up; safe under repeats,
reordering, crashes and concurrent edits.

Hard limits that shape the design:

1. A bot cannot edit a resident's Matrix message. The direction Outline → Matrix can therefore
   never be "the message follows the page" for minutes a person posted. It can edit its own
   message, which is the one place where that direction exists (decision 11).
2. Outline sends the bot no change events, and its API has no revision-conditional write. What
   it has is a patch that replaces a given text (`findText`), which fails cleanly when that text
   is no longer there.
3. Outline rewrites Markdown (escapes, list marks, spacing) whenever a page is saved, and its
   Markdown has no empty lines inside a block sequence.
4. People write minutes in many shapes; a reader that must understand a text before it can
   store it loses the texts it does not understand.

## Options

**A. An internal canonical model, both surfaces as projections of it.** The bot parses minutes
into a model and renders the page and the message from it. Rejected: the page would be the
bot's rendering, so every manual edit in Outline has to survive a parse and a render (limit 3
and 4), or is overwritten. Content the model has no place for is lost. It also makes
correctness of storage depend on correctness of parsing.

**B. Direct sync with revision bookkeeping and semantic merging** (match the message's topics
to the page's topics and merge item by item). Rejected: it needs to understand both texts to
move either, fails in the same way as A on free text, and would spread a message's lines over
a page people are writing.

**C. Outline is the store; the message is carried into one delimited region of the meeting's
page as text; the region is merged line by line; reading is a separate step.** Chosen.

Within C, the previous attempt on this branch wrote the section and gave it up for good at the
first change in the wiki. That keeps the wiki safe but ends the sync at the first touch, which
is exactly when two people start working on the same minutes. Replaced by a merge.

## Decision

1. **One page per meeting.** Chat minutes are a section of the meeting's page (or, without a
   meeting, of a page of their day whose ID the bot chooses before making it). No copy, import
   or generated document exists beside it.
2. **Carrying text and reading it are separate.** The section is the message, line for line
   (`minutes::to_wiki`). What is read from it for the lists (`record.rs`) can be wrong or empty
   without any text being lost, and only reads what a person marked.
3. **Identity is never a title or a date.** Meeting = calendar occurrence; page = Outline
   document ID (chosen and saved before creation); message = Matrix event ID (an edit keeps
   it). The section is found on its page by its notice.
4. **Three-way merge by lines** (`merge.rs`). The bot keeps, per line of the message, the line
   of the section that holds it. The message's changes are applied to the section as the wiki
   has it now; a line changed on both sides stays the wiki's and the thread is told which
   lines were not carried over. The bot only ever replaces or removes a line it wrote and
   nobody changed.
5. **Every write that replaces text is a compare-and-swap of text just read**; the section's
   writes are saved before they are made (`Filing::writing`). No whole-page writes, no
   last-write-wins, no retry that could apply an old text. Not compare-and-swap, and said
   here: a new section goes in by a patch at a marker or heading, else by an append; taking a
   section off is not saved before (a lost answer is recognised from the page at the next
   tick); a day's page the bot made is compared with what the bot wrote and then trashed,
   which is two calls, not one.
6. **The page is polled** (15 minutes, 30 days) because nothing else tells the bot about a
   change. A changed section makes the page "ahead": the lists follow the page, the section's
   notice and the bot's reply in the thread say the page is the current text.
7. **What is read once the page is ahead** is the message with the wiki's changed lines put in
   (`minutes::with_wiki_changes`), not the section alone: with limit 3 the section alone reads
   differently from its message in about a third of random minutes, which would change the
   lists by itself the moment someone touched the page.
8. **The bot's own parts of a page are regenerable and never input**: the result box at the top
   (the meeting at a glance) and the notices. The box is rewritten after the close only while
   it still reads as the bot wrote it.
9. **Attendance and author fields are gone from the templates**; pages that have them keep
   them untouched. Lines of a chat message that say who was there, who led and who wrote
   are not carried onto the page either (`record::people_lines`, the owner's word of
   2026-12-03).
10. **Legacy copies are not touched automatically.** `!minutes migrate` (dry run) and
    `!minutes migrate apply` move only copies the bot alone wrote, by their stored IDs, and
    archive (never delete) what they replaced.

11. **A closed page stays the minutes** (`engine/follow.rs`). For 30 days the bot reads a
    closed page every 15 minutes and compares what it gives (its decisions, its open tasks,
    its topics) with what was last applied; a difference that has stood for an hour is
    followed by the decision list, the open tasks, the result box and an edit of the bot's
    own message. Comparing what the page gives, not its text, is what keeps the bot's own
    writes to the page from making it follow again; comparing the page's content, not the
    message the bot would write of it, is what keeps a change of settings or of the bot's
    version from editing the messages of pages nobody changed (second review).
12. **The section ends at a line only the bot writes**, not at a rule: people put rules into
    minutes they tidy, and one inside the section would have ended it there.
13. **What a sender withdraws in Matrix is not kept in the wiki**: the bot's own lines come
    off; only lines people changed or added there stay, marked and never read. The same for
    one of several messages: its part comes out of the section, people's lines of it go
    under the notice (`minutes::cut_withdrawn`).
14. **A page that is archived or deleted is waited for**, not given up: restored, its section
    follows its messages again (a withdrawal too), when that is within the 30 days the page is
    looked at. Only a section people dissolved is theirs for good.
15. **No PDFs.** The page is the minutes; nothing is rendered, attached or posted as a file.

## Invariants (each has tests)

1. A meeting has at most one page, and a page at most one chat section; no flow creates a
   second document for minutes. (Exception, as before this change: minutes filed by their day
   because the meeting's page did not exist yet, the wiki being down when it was due, get a
   page of their day, and the meeting's page is made later beside it.)
2. Every line of a filed message is on the page, or the thread was told it is not. (By
   design not carried: rules outside code blocks, a first line that only repeats the page's
   title, a page's own marker lines pasted along with minutes, and the lines that say who
   was there, who led and who wrote.)
3. The bot never replaces or removes a line a person changed or added in the wiki.
4. A write that replaces text is not applied unless that text is on the page as just read.
5. Repeating any step (the same event, a retry, a restart at any saved point) changes nothing.
6. The bot's own writes never make it write again (no loop).
7. Nothing is read as a decision or a task that a person did not mark as one; the bot's boxes
   and notices are never read as minutes, and neither is withdrawn text that stayed on a page.
8. A section nobody touched reads exactly as its message.
9. The room never gets a second copy of minutes that are already in it.

## What is guaranteed, and what is not

Guaranteed is convergence by idempotent reconciliation, not exactly-once delivery: after any
sequence of repeats, reorderings and crashes, the next tick that can reach the wiki and the
room brings the page, the lists and the thread to the state the messages and the page imply.

Not guaranteed, and said where it shows: that a wiki change is seen sooner than 15 minutes;
that a person's change of formatting alone in a line survives a later edit of that line in the
message (limit 3 makes it indistinguishable from Outline's own rewriting); that the bot's
message of wiki-origin minutes follows the page sooner than an hour and a quarter after its
last change, or at all after 30 days; that topics moved on at the close are moved again when
the page changes later.

## Consequences

- One document per meeting, whichever way its minutes came, and the same layout: box, (chat
  section,) topics, tasks.
- The first change in the wiki no longer ends anything.
- More state per filing (the line pairs), and one page read per watched filing every 15
  minutes.
- The design leans on one Outline behaviour that could only be tested against the fake here:
  `documents.update` with a multi-block `findText` taken from `documents.info`. The integration
  test `chat_minutes_in_a_real_outline` exercises exactly that and has to pass against the
  deployed Outline before a deployment.

## Review (2026-12-03, independent)

Found and fixed in the working tree: a withdrawal whose removal landed but whose answer was
lost turned the filing into "the page's own text" for good, so the same message taken again
never reached the page; a section whose closing rule a person deleted ran on to the next rule
on the page (the PDF's link adds one, on pages closed before 2026-12-03, when the bot still
made PDFs) and swallowed the page's topics; a rule inside a code
block was dropped from the page; a quote right after the title line was taken for a reply's
fallback and dropped; withdrawn text left on a page was read as the page's decisions at the
close although the thread had said they were taken out; `merge::key` did not tell "1,5" from
"15"; the line matching needed memory of the square of the lines (a 64 KB message of short
lines: gigabytes at every tick). Each has a test. Left as they are, with the reasons, in
docs/HANDOFF-OPUS.md §11.

## The owner's decisions after the review (2026-12-03)

Put to the owner as open questions by the review, decided, and implemented with tests:
the section's end line instead of a rule (decision 12); withdrawn minutes leave only people's
lines behind (13); an archived or deleted page is waited for (14); the closed page stays the
minutes and the bot's message follows it (11), made possible by the owner's fifth decision,
that no PDFs are made (15), which removed the last artefact a close froze. None of the four
later changes was reviewed by a second model, and decisions 11 to 14 have not run against a
real Outline (docs/HANDOFF-OPUS.md §12).

## Second review (2026-12-03, of decisions 11 to 14)

Found and fixed, each with a test that failed first: the closed page's comparison included the
message as the bot would write it now, so switching `from_chat` off (and likewise a renamed
plenum or a new version of the bot) edited every room message of the last 30 days without
anyone changing a page; a task ticked on a closed page stayed open once the next meeting had
closed (the open tasks carry it as "… (since …)"); a message withdrawn while its page was
archived or deleted left the bot's lines on the page for good, and the same message taken again
later was refused by its own section; an edit while the page was away did not count for the
lists, as the thread was told it would, when people had changed the section before; a message
with a page's marker line (minutes pasted from a page) could not be a section at all. What is
left open: docs/HANDOFF-OPUS.md §13.
