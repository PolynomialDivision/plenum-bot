# Minutes from the chat

Residents often post a plenum's minutes as a message in the room instead of writing them on
the meeting's page in the wiki. With `[minutes] from_chat = true` the bot takes such a message
into the wiki, so the wiki stays the archive and the room stays the place people write in.
Off by default: then nothing here happens and the bot behaves as described in
docs/PLENUM-PAGES.md.

> **Changed on 2026-12-19** (docs/quiet-plenum/IMPLEMENTATION.md): the bot takes minutes in
> silence. §6 (the 📥 reaction, the thread reply, the pin), §8 (minutes from the wiki as one
> message) and, in §7 and §9, the reminder that no minutes came and the template posted before
> a meeting are gone; `nudge_days`, `pin` and `template` in §10 are read and do nothing. What
> a thread reply said is what `!minutes` answers when it is sent as a reply to a filed
> message; what nobody asked for and someone should know (minutes not taken, lines that were
> not carried over, a page that follows its messages no more) goes to the log and the admins'
> own chats. The template is given on `!minutes template`. Filing, merging, the close and the
> lists (§1 to §5, the rest of §7, §11) are as described.

## 1. One record per meeting, two doors

The meeting's wiki page is the record: one page per meeting, whichever way its minutes came.
Minutes reach it either as text people write on the page or as a chat message, which the bot
writes onto the same page as a section. Afterwards the same three things hold: the minutes
can be read in the room, they are on the meeting's page in the wiki (one page, no second
document), and their decisions and tasks are in the plenum's lists.

The bot never keeps a text of its own. It carries text between the two places and keeps only
what it needs to do that again safely (which message, which page, which lines it wrote). The
two surfaces are not symmetric, because Matrix is not:

| Minutes came as | On the page | In the room | Later changes |
|---|---|---|---|
| a chat message | a section of the meeting's page (§2) | the message itself; the bot's reply in its thread | an edit or deletion of the message is carried into the section; a change of the section in the wiki stays, is read for the lists, and the reply says the page is ahead |
| text on the page | the page | one message at the close (`publication: full`) | the page stays the minutes: for 30 days the bot edits its own message, the lists and the result box after the page (§8) |

What Matrix does not allow is not attempted: the bot cannot change a resident's message, so a
change in the wiki never becomes a second copy of the minutes in the room. It is said once, in
the reply the bot already has in the message's thread (an edit of that reply, which pings
nobody). There are never two near-identical minutes in the room: a meeting with chat minutes
gets no summary and no minutes message at its close.

Two things are kept apart on purpose (docs/adr/0001-one-page-minutes.md):

1. **Carrying the text over**, in full and without understanding it. Every line of a message
   is a line of the section, but for a rule and a first line that only repeats the page's title
   (§2). Nothing is dropped for not being understood.
2. **Reading it** for decisions, tasks and postponed topics (§5). Only what a person marked is
   read; a text that is read wrongly, or not at all, is still all there.

Not done, on purpose: a web form or widget, the bot leading the meeting in the chat, a
language model that structures or summarises, merging by title or date.

## 2. The section on the page

Chat minutes are a section of the meeting's page, between the result box and the topics:

```
:::info
📥 Posted in Matrix on 22 November 2026 at 21:14, edited at 21:40 · [View in Matrix](https://matrix.to/#/…)
:::

(the message, line for line)

⬆️ End of the minutes from Matrix (please leave this line).
```

The notice says when the message was posted and last edited (the events' own times, in the
plenum's time zone) and links it; nobody's name (the link shows who posted). With several
messages it says how many, and each part starts with its own time and link. The section ends at
its end line, "⬆️ End of the minutes from Matrix (please leave this line)." (`page::SECTION_END`),
a line only the bot writes, in the manner of the page's other marker lines. It is not a rule:
people put rules between topics when they tidy minutes in the wiki, and one inside the section
would end it there, with everything below it taken for removed. A message's own line that reads
like the end line is written as code, so it cannot end the section. Not carried over: a rule
in a message outside a code block (Outline makes the line above a rule its heading, and a rule
has no words the merge could follow), a first line that only repeats the page's title
("Minutes House plenum 22.11."), and a marker line of a page's own ("➕ The bot writes the
result here …", "➕ Topics from the chat …", the old agenda's and the PDF's line;
`page::is_page_marker`), which minutes pasted from a page bring along: in the section it would
end it, and the bot's writes at the page's marker could land there instead.

Not carried over either, by the owner's decision that a page has no attendance and no author:
the lines of a message that say who was there, who led the meeting and who wrote the minutes
(`record::people_lines`; "Anwesend: …", "Entschuldigt: …", "Moderation: …", "Protokollant: …",
"Present:", "Minutes by:" and the like, as a line, in bold, as a heading or as a list item;
also two of them joined in one label, "Moderation & Protokoll: …", "Moderation/Protokoll: …").
Under such a label standing alone, the names go with it: the list right below it, or one line
of plain text right below it. This is cautious on purpose, since what is left out is not on
the page: a line with a colon, a heading, a line in bold, a marked line or a checkbox is never
taken for names, so minutes that go on right below an empty "Anwesend:" stay; a sentence
("Anwesend waren Anna und Ben.") stays as well. And only what reads as names and nothing else
is taken (`record::names_like`: "Anna, Ben und Cara", "anna, ben", "alle außer Ben", "Eve (ab
20 Uhr Anna)", a mention): a topic may be named like such a label, so "Moderation: wechselt ab
Januar monatlich" stays, and so does a heading "## Moderation" with the text below it. The lines stay in the Matrix message, the
thread is not told, and what people write into the section in the wiki is theirs whatever it
says. Without a meeting (or when the meeting's page is deleted or
archived at the time they are filed) the minutes get a page of their day,
"<Name> YYYY-MM-DD" below "<Name>: Minutes", made with the section in it; the bot chooses that
page's ID before it makes it, so a retry after a lost answer finds it instead of making a
second one.

**Both sides may change the section** (`merge.rs`). The sender edits the message; people edit
the page. For each line of the message the bot keeps the line of the section that holds it, as
Outline gave it back after the write (`Filing::pairs`). A change of the message is then applied
line by line to the section as the wiki has it at that moment:

- a line the message changed or deleted is replaced or removed only where the section still has
  the bot's line, compared by its words and signs (`merge::key`: letters, digits, emoji and
  the separators between two digits, so "1,5" is not "15"; not other ASCII punctuation,
  backslashes, spacing or case, which Outline rewrites);
- a new line goes in behind the line it follows in the message;
- a change of a line that was changed in the wiki too is **not applied**: the wiki keeps its
  version, and the thread gets one reply with the lines that were not carried over ("⚠️ Not
  carried into the wiki …", at most 40 of them quoted), so nothing is lost without a word;
- lines the message did not touch are never written, and lines people added are theirs.

So the bot only ever removes or replaces a line it wrote itself and nobody changed since. There
is no "last write wins" and no point after which the bot gives up a section for good.

**Every write is a compare-and-swap.** The page is read first; the write replaces exactly the
section as it was just read (Outline's `documents.update` with `findText`). The rest of the
page is never part of a write, and a section someone saves at that same moment is not found, so
not overwritten: the next tick reads again. After three such misses in a row the change waits
for the next check of the section, and the reply says the last edit is not on the page yet. The
write is saved before it is made (`Filing::writing`): a section that reads like it afterwards
is the bot's own write whose answer was lost, not a change by people.

**A change in the wiki is noticed without an event.** Outline sends none, so the bot reads the
pages of chat minutes every 15 minutes for 30 days after the minutes' last change
(`check_sections`), and at the close. A section that reads otherwise makes the page *ahead* of
its message (`Filing::ahead`): the plenum's lists follow the page (§5), the notice gets
"· changed here since: this page is the current text", and the bot's reply in the thread says
the same. It never claims the message is the current text.

**What is the page's own text is left alone.** The section is the bot's only while its notice
and its end line are there. An end line found only behind a line of the page's own structure
(the result marker or box, the topics' marker, the PDF's link on a page closed before
2026-12-03, another section's notice) is not the section's: a section whose end line was taken
away never swallows the page's topics. When people dissolve it (take the notice or the end
line away and work the text into the page), the bot writes it no more and follows it no more;
the reply says so, and the first edit of the message that no longer reaches the wiki gets one
reply of its own. Nothing is made again in its place.

**A page that is archived or deleted is waited for.** Nothing can be written to it, so nothing
is tried (`Filing::away`); the messages still count for the plenum's lists (an edit that does
not reach the page makes them what is read, also where people had changed the section), and
the first edit that does not reach the wiki gets one reply that says so. The page is looked for
at every check, for 30 days after the minutes' last change: restored (an archive by mistake is
easily made in Outline), the section follows its messages again and takes the edits it missed,
a withdrawal too. Restored later than that, it is seen at the next edit of a message. Nothing
is made in its place meanwhile.

**Withdrawn minutes** (the message deleted, or `!minutes undo`): a section nobody changed comes
off the page (a day's page with nothing else goes to the wiki's trash, which keeps it 30 days).
In a section people changed, the bot's own lines come off as well: what the sender took back
in Matrix is not kept in the wiki. The lines people changed or added there stay, under a notice
that the minutes were withdrawn in Matrix, up to the end line; the reply says so. The
decisions and tasks leave the lists, and the lines left on the page are never read for them
again, not at the close either (`page::withdrawn_section`): to make them count, take that
notice away. A page archived or deleted at the time is waited for (below): restored, the
withdrawal is carried out then. A removal whose answer was lost is finished at the next tick
from what the page shows, and a message taken again later gets a section of its own again.
When one of several messages is withdrawn, the same holds for its part of the section
(`minutes::cut_withdrawn`). A part is what stands from the message's own "Posted …" line to
the next message's. The bot's untouched lines in it come off; the lines people changed or
added in it are moved out of the section, under the withdrawn notice right after it, and are
read no more; that message's reply in the thread says so. The section goes on with the
messages that are left (with one left, without the "Posted …" lines). Outline's history has
the page as it was. Only when none of the part's lines can be found on the page any more
(people rewrote all of it since the bot last read it) is nothing moved: what they wrote is
theirs and stays where it is.

A message's text is converted so it cannot break the page (`minutes::to_wiki`): a chat line
break becomes a paragraph break (list items and table rows stay together), code blocks stay as
they are, a line cannot open a notice (`:::`), mentions keep their label, images become links,
links other than http, https and mailto become text. A message whose structure is only in its
HTML (`formatted_body`: a bridge, a client without Markdown) is read from the HTML (`html.rs`).

## 3. Which messages

A message is taken when

- its first non-empty line starts with "Protokoll", "Plenumsprotokoll", "Plenumprotokoll",
  "Kurzprotokoll", "Ergebnisprotokoll", "Minutes" or "Protocol" (any case, after `#`, `*`,
  emoji and spaces), that line is at most 80 characters long and has no `?` (a question about
  the minutes is none), and at least three more non-empty lines or 300 characters follow, or at
  least one more line and a labelled line (§5) is read from it (short minutes); or
- someone answers it with `!minutes`; or
- it is `!minutes`, a line break and the minutes.

A rule, not a guess: a miss is repaired with one reply, a wrong take with `!minutes undo`. Not
taken by itself: the bot's own messages, `[members] keep`, and what the first sync of a fresh
Matrix store brings back (no handler sees it: `mxbot_common::dispatch`). The 15-minute rule of the
commands does not apply to a plain minutes message: one posted while the bot was away is taken
when it is back. At most ten messages per plenum and day (a move counts too).

Several plenums in one room: the key or the name in the first line decides, else the thread
reply asks for `!minutes <key>`.

`!minutes` as a reply reads the message as it shows now (its sender's latest edit, of the newest
ten). On a message filed already whose text reads otherwise now (an edit the bot missed: it
could not decrypt it, or the sync had a gap), it is followed like an edit ("📥 Updated from the
message as it reads now."); with the same text it is "filed already". An answer to the bot's own
thread reply is about the thread's first message, and so are `!minutes undo` and `!minutes
<day>` typed in a thread without answering anything: the thread reply says to answer there. A
bare `!minutes` that answers nothing is the overview, in a thread too; switched off (`from_chat
= false`) it is the overview as a reply as well, as it always was.

## 4. Which meeting

A day in the first two lines (`15.11.`, `15.11.2026`, `2026-11-15`, `15. November`, `15 Nov
2026`) picks the plenum's meeting on that day (with two that day: the latest that has started).
Without a year it is the latest such day not after today, at most 60 days back; a day in the
future is ignored. Without a day it is the latest meeting that has started, at most 21 days
back. Without either the minutes are filed by their day (a spontaneous meeting needs no calendar
entry). A day in the first two lines that is not used (still to come, too far back, no such day)
is said in the thread reply, with how to move them (`minutes::unused_day`, from the text and the
day it was posted). Cancelled and skipped meetings are not candidates. `!minutes <day>` as a
reply moves filed minutes to that day's meeting, for the same people as `!minutes undo`, and
counts in the ten a day; the section leaves the old page (as at a withdrawal, §2) and is
written onto the new one.

## 5. What is read

One reader (`record.rs`) for chat minutes and for pages, so the way minutes came does not
change how they are read. The text is parsed as Markdown; each line is then a topic (a
heading, a line in bold, a short line ending with a colon, a list item with points below it; nested topics keep their parent; a numbered heading or bold line, "## 2. Aufgaben" as the template writes the page's topics, is a topic whatever its title; so is a plain line with a topic's number, "TOP 1: Heizung", "Punkt 2 – Garten", "Item 3: Bins"), a label that opens a section, an item, or text.

An item is a line a person marked:

| Kind | Marker | Labels (also German) | Goes to |
|---|---|---|---|
| decided | ✅ ✔ ✓ 👍 | Decision, Decided, Approved, Beschluss, Beschlossen … | decisions |
| compromise | 🤝 | Compromise, Kompromiss | decisions, marked 🤝 |
| rejected | ❌ ✖ ✗ 🚫 ⛔ ❎ 👎 | Rejected, Abgelehnt | decisions, marked ❌ |
| postponed | ⏳ ⌛ ⏸ ⏭ 🔜 | Postponed, Deferred, Not reached, Vertagt, Verschoben, Nicht besprochen … | postponed; the topic moves on |
| task | ➡️ 👉 📌 ☐ 🔲, `- [ ]` | Task, To do, Action, Aufgabe … | open tasks |
| done | ☑ ☒, `- [x]` | Done, Erledigt … | closes the open task |
| open question | ❓ ❔ ⁉️ 🤔 | Open questions, Offene Fragen | the result box |
| information | ℹ️ ❗ ❕ ‼️ ⚠️ 📢 📣 🔔 | Info, Wichtig | the result box |

A label works on one line ("Beschluss: …") or as a section ("Tasks:" and its lines); a label
left empty ends at an empty line unless a list follows it (the result's label, "**Outcome**"
or "**Ergebnis**", waits over one empty line for its result, as the template is filled in). A typo in a label of seven letters
or more is forgiven when it is one letter dropped, one added or two neighbours swapped, with
the first letter right ("Beschlus:", "Aufgbae:"); a letter replaced is no typo ("Ausgabe:" is
no task). `→` and `->` mark nothing (people write them for "so"), nor do coloured circles. A
topic may have several outcomes of different kinds (one installation approved, the others
deferred): each is an item of its own. A topic's result that says "not now" ("Outcome:
vertagt", "Ergebnis: vertagt auf Januar", or "**Outcome**" and on the line below it "Vertagt",
"später" or "next time") puts the topic off, as on a page, and so does a decision that says
it ("Beschluss: vertagt"); the words that are no labels but say "not now" as all a result
says are `record::LATER` ("Später: Kuchen in der Küche" and "Kosten: noch offen" put nothing
off). A list under a label ("Beschlüsse:", "Aufgaben") below a label of what a topic is about
("**Background**", "**Hintergrund**") is a part of that, up to the result's label, another
label, a heading or the next topic. Each word has its counterpart in German and in English;
all of it, and what was taken out on 2026-12-03 (a label and a dash, a label in round
brackets, "Resolved:", "Auftrag:" and the like): docs/PLENUM-PAGES.md §16. "Next plenum:" lists what the next page is to have; on
one line, an entry that names a day, a time, a weekday or a month is the next meeting's date
and place, not a topic, and "next/nächste" must be followed by plenum, meeting and the like
("Nächstes Treffen mit der Hausverwaltung:" is no agenda). Emoji are read with or without
their variation selector. The label and marker tables are `record::LABELS` and
`record::MARKERS`.

Only what is marked is read. A line is never a decision because of where it stands or what it
sounds like, a task has an owner only if the line names one ("➡️ Supporter wanted" is a task
without one), and code blocks and tables are not read (quoted lines, `>`, are). Not entries: a label with nothing after
it, a lone `-`, "none", "keine" and the like, a postponed entry that is only a date (but a
marked one under a topic, "Vertagt: auf Januar" or "⏳ 22.11.", puts that topic off, as on a
page), and an
open checkbox under "Done:" (the template's open tasks nobody ticked), so a template posted
back unfilled is no minutes at all (`minutes::is_minutes`). A done line closes the open task
with the same text or one it is a part of, with at least three words; a name alone closes
nothing (`minutes::closes`).

**Which text is read.** While the section is as the bot wrote it, the messages are read. Once
the page is ahead (§2), what is read is the message's text with the wiki's changes put in
(`minutes::with_wiki_changes`): a line changed in the section stands in the place of the
message's line, a line added there behind the line it follows. A section nobody touched
therefore reads exactly as its message, and a change in the wiki changes what is read by just
that change. (The section alone would not do: Outline's Markdown has no empty lines, and in a
message an empty line ends a list of tasks.) The bot's own boxes and notices on a page are
never read as minutes (`page::without_box`).

The readers of pages (`protocol::extract`, `page::topics`) read a page's topics, their results
and the page's checkboxes for the close, by the same markers and labels as a message is read
(docs/PLENUM-PAGES.md §16 has the words and the ways of writing them, and what is
deliberately not read).

## 6. In the room

The bot reacts with 📥 to a message it filed, at once when it takes it (also while the wiki is
down), and answers once in its thread when the section is on the page (clients without threads
show a normal reply): the meeting, the page's link (none in a `confidential` meeting) and what
it read, or that nothing was recognised and how to mark lines; for a kitchen also that the
whole house can read the page; with several messages filed for one meeting, how many and how to
replace an earlier one. Later changes edit that reply, which pings nobody: an edit of the
message (what is read now), a section changed in the wiki ("✏️ Changed in the wiki since: the
page is the current text"), minutes that are the page's own text now, a withdrawal.

A new reply, which does notify, comes only when someone has to act, and once each: lines of an
edit that were not carried over because the wiki had changed them (with the lines), and an edit
of a message whose minutes are no section of a page any more.

The latest minutes of the plenum (a resident's message, or the bot's minutes message from the
wiki, whichever meeting is later) are pinned in the room, with one `m.room.pinned_events` built
from the server's current list; the bot unpins only what it pinned itself. A room that does not
let the bot pin is logged once. `!minutes undo` takes the bot's 📥 off the message again.

These are answers to something a person did: they are sent in `quiet` plenums too. The
reminder that no minutes came and the template after the reminder are automatic messages and
follow `messages` (`engine::sends`).

## 7. The close

A meeting whose page has no result and no decision does not close empty at its closing time any
more: it waits up to `wait_days` (7) after its end for minutes from the chat, reading its page
at most every 15 minutes. Once, `nudge_days` (2) after the end and only with `messages all`, the
room hears that no minutes came (both ways, the page's link). A meeting with chat minutes
closes once it is over and they have not changed for an hour (`chat_flow::QUIET`; a message
taken, edited, withdrawn, taken again or moved starts the hour again, `Filing::changed_at`), at
the usual closing time too: the first version of a message is rarely the last, and the close is
final. Withdrawn within the hour, the meeting is one without chat minutes again (it waits, or
closes as before, with all its topics). After the wait it closes as before. A page somebody wrote a
result or a decision on closes at the usual time; `!minutes done` closes at once. The next page
opens by the clock as before.

With chat minutes the close takes the page's decisions and tasks plus the minutes', minus the
tasks a done line closes. When later pages are open already (`page_after_days`), what a close or
a done line resolves is remembered for them (`done_for_open_pages`, with the latest start among
the open pages), so an unticked checkbox of it on those pages does not open it again; a task
ticked on the earlier page counts the same way. The memory goes once those pages are closed: the
same words written as a new task on a page made later are a task of their own. Of the page's
topics without a result only those a "Postponed:" line names move on; postponed lines that name
no topic become topics of their own on the next page; the others count as dealt with in the chat
minutes. The opposite default (carry everything) is what filled the pages before.

The result box at the top of the page is the meeting **at a glance**
(`page::result_box_full`): what was decided, rejected (❌) and agreed as a compromise (🤝),
the tasks with who has them, open questions, information, what moves on and what the next page
is to have. It is made from the page and the chat minutes as they read at the close (the
section as the wiki has it, §5), never from the box itself, and it is the bot's: its content is
not read as minutes. The chat minutes' section stays below it. No summary or closed note
goes into the room: the minutes are there already. What the messages say is
read before the section is written or the room answered, so a close while either fails has it.

Minutes that arrive or change after the close (or have no meeting) are applied to the lists:
their decisions replace theirs in the overview, the decision list gets a block when they differ
from what it listed ("(updated <day>, <time>)" after the first, "(withdrawn …)" when the
message is gone), new tasks join the open ones and tasks that left the message leave them, done
lines close them, new postponed topics wait for the next page. The new tasks also go onto the
next page when it is open already (as open checklist items, once; one ticked there already
counts as there): its close takes the open
tasks from it and would drop what it never had. Tasks of minutes filed by a later day than a
meeting stay open when that meeting closes. The same holds when the section is changed in the
wiki after the close: the lists follow the page. The result box of the closed page is then
written anew, by compare-and-swap of the box as just read, while it still reads as the bot
wrote it (`Close::box_written`); a box people changed, or took away, is theirs and stays. A
deleted message, or `!minutes undo`, withdraws the minutes (§2): their decisions and tasks
leave the lists and the thread hears "Withdrawn".

## 8. Minutes from the wiki as one message

With `publication: full` and `messages all`, a meeting whose minutes were written on the page
gets them at close as one message instead of the summary: date, each topic with its result, the decisions, what was postponed,
the open tasks (without those withheld from the chat), the page's link, with the mentions the
summary had. No tables (not every client renders them), checkboxes as ☐. Above 16 000
characters the room gets the summary instead, with the link to the page. `link` and `confidential` are
unchanged. Once the message (or, for a page too long, the summary) is sent, the page gets a
notice in the form chat minutes have: "📤 Posted in Matrix on <day> at <time> · View in Matrix"
(the time the message was sent, in the plenum's time zone; once; never before something was
sent). It gives times and never says the message is current.

**The page stays the minutes after the close** (`engine/follow.rs`). Matrix lets the bot edit
its own message, so this is the one direction wiki → room that exists. For 30 days after the
meeting (or after the last change followed) the bot reads the closed page every 15 minutes.
It compares what the page gives, not its text: its decisions, its open tasks and its topics
(what the room's message and the box are written from). The bot's own writes to the page (the
box, the notices, the chat section) change none of these, so they never make it follow again;
and the room's message of a page nobody changed is not edited when only the settings (say
`from_chat` switched off), the tasks later meetings keep from the chat or the bot's way of
writing the message changed. A page people did change gets the message as the bot writes it
then. When the page says something else and has said the
same for an hour (people save while they are still writing), then, each step safe to repeat:

1. changed decisions get a block in the decision list, "(updated <day>, <time>)" with the time
   the changed page was first seen ("page updated" where the meeting has chat minutes too);
2. the plenum's lists follow (`lists_follow`, the same as for chat minutes after a close): a
   task ticked or taken out on the page is open no more, a new one is open and goes onto the
   next page when that is open already;
3. the result box is written anew, only while it still reads as the bot wrote it;
4. the bot edits its message in the room to what the page says now (an edit pings nobody; one
   transaction per change of the page, so a retry sends nothing twice);
   a message that became the summary because the page grew too long gives up the pin, one
   that became the minutes again takes it back;
5. the page's notice gets ", updated on <day> at <time>" (the line replaced as just read; a
   notice people took off is not put back).

A change taken back within the hour changes nothing. A page that is archived or deleted is
left alone and looked at again at the next check. A page closed by a version before this one is
followed from how it reads at the first check: what the lists and the room had is not known,
so nothing is changed on a guess. Not followed: which topics moved on to the next page (that
was decided at the close). Nobody's name, no attendance: the page template has neither any
more, and pages that have them keep them.

## 9. The template

"<Name>: Chat template" in the plenum's collection, made by the bot with a default (English)
and edited by people like the page template; the template is the document's first code block
(so its lines stay lines in Outline). One the bot made and nobody changed follows a new default,
an edited one stays (`written`, as for the page template). Placeholders: `{{plenum}}`,
`{{date}}`, `{{weekday}}`, `{{time}}`, `{{iso_date}}`, `{{topic}}` and `{{open_tasks}}` (one
`- [ ] <task>` per open task). The lines from the one that has `{{topic}}` to the next heading,
rule or placeholder are a topic's block: it is written once for each topic of the open page,
with `{{n}}` as the topic's number (`protocol::topic_blocks`). The topics and the tasks are
only named for a meeting shared in full; without topics the block stands once, without a
title, to write the topics into. (`{{topics}}`, one `## <title>` per topic and nothing below
it, still works in a template that has it.) A person mentioned in the wiki is `@Name` there
(the wiki's link is no use in the room). The default has the shape the house writes its
minutes in: a title line; for each topic `## <n>. <title>`, "**Background**" and
"**Outcome**", below which each result is a line with its marker ("✅ Approved: …",
"⏳ Deferred: …", "➡️ ToDo: …"); "## Next Plenum – Agenda" for what the next page should
have; "## Done" with the open tasks to tick. More labels below a topic ("**Discussion**",
"**Open questions**") are carried as they are and read for marked lines only. Nothing in
it is mandatory, there is no attendance and no author, and the markers (✅ ❌ 🤝 ⏳ ➡️ ❓ ℹ️) are
named in the template's document and in the answer to `!minutes template`. A template the bot
made and nobody changed follows a new default; an edited one stays. A template posted back
unfilled is not taken as minutes.

The template is posted as a message of its own, nothing before or after it, as plain text (as
Markdown a label followed by a lone `-` would show as a heading), so "copy" on a phone copies
exactly it: by itself right after the reminder (`template = true`, `messages all`, once
per meeting), and after a one-line answer to `!minutes template`. The automatic one is never
deleted (a deletion leaves a placeholder, and it is often needed a day later); it is edited once
to one line when the meeting's minutes are filed, or when the meeting closes without any. One
asked for with the command is an answer and stays as it is.

Everything the bot says is English; German is only read (the keywords and the labels).

## 10. Configuration and state

```toml
[minutes]
from_chat = false   # take minutes posted in a plenum's room
wait_days = 7       # a meeting without results waits this long for them (0-30)
nudge_days = 2      # one reminder that no minutes came, this long after the meeting (0 = none)
pin = true          # pin the latest minutes message in the room
template = true     # post the fill-in template after the reminder (messages all only)
```

A top-level table (an older image ignores it, as `[pages]`); its keys are checked. What the bot
keeps of chat minutes is `store/minutes.json`, a file of its own beside `state.json` (as
`settings.json`), so a rollback to an older image neither drops nor overwrites it; the older
image closes meetings by the 12-hour rule again. A save writes `state.json` first and
`minutes.json` last: stopped in between, the lists are ahead of what the filing says is applied,
and the next apply finds them so (nothing is added twice), never behind it.

What a filing keeps (`state::Filing`): the messages taken (event ID, times, text as last seen),
the page its minutes are a section of (`page`; chosen and saved before the first write), the
ID of a day's page (`doc_id`, chosen before the page is made), the line pairs of §2 (`pairs`),
the write under way (`writing`), whether the page is ahead (`ahead`), what the thread still has
to hear (`skipped`, `unwritten`), the section as last seen (`seen`, `checked_at`), and what was
read and applied to the lists (`read`, `applied`). The identity of minutes is never their title
or date: a meeting is its calendar occurrence, a page its Outline ID, a message its event ID.

The guarantees are those of an idempotent reconciliation, not of "exactly once": every step
saves what it is about to do before it does it (or, for taking a section off, tells from the
page afterwards that it was done), compares with what is there, and can be repeated. An event delivered twice, an older edit after a newer one (`Taken::text_at`), a
restart at any saved point, a write whose answer was lost, a wiki or a homeserver that fails
(retried at every tick): none of them makes a second section, a second page, a second reply or
a second entry in the lists. The text of the taken messages is kept, so a failed write is
retried and a restart needs no room history. At most 60 filings per plenum are kept; older
sections stay in the wiki. Message text is never logged.

## 11. Edge cases

| Case | What happens |
|---|---|
| The bot was down when the minutes were posted | the next sync brings the message and it is taken; after a fresh store it is a replay and skipped, `!minutes` as a reply takes it |
| The bot cannot decrypt the message | it waits for its key (up to an hour) and is taken when the key comes; `!minutes` as a reply reads it once the key is there, else says it cannot read it |
| Minutes in two messages | the first by its first line, the second with `!minutes` as a reply; both in one section, each part under its time and link |
| The same text posted again | refused by its fingerprint |
| A corrected version posted as a new message | both are in the section, and both replies say so; the old one is deleted or answered with `!minutes undo` |
| An edit removes the first line's keyword | the message stays taken; only a deletion or `undo` withdraws it |
| An edit by another account, older than the version kept, or delivered twice | ignored |
| Minutes posted before the meeting ended | filed; the close waits for the end and a quiet hour |
| The meeting moves in the calendar | its page is renamed, the section moves with it |
| Someone edits the section in the wiki | their lines stay; the message's later edits go into the other lines; the lists and the box follow the page; the reply says the page is ahead |
| The message and the wiki change the same line | the wiki's line stays; one reply names the lines not carried over |
| Someone saves the page while the bot writes | the bot's write is not applied (it replaces only the text it just read); the next tick reads again |
| Someone dissolves the section | the text is the page's own; the bot writes and follows it no more; the reply says so, and an edit that no longer reaches the wiki is answered once |
| Someone archives or deletes the page | nothing is written meanwhile; the messages count for the lists; an edit that does not reach the page is answered once; restored, the section follows its messages again (§2) |
| Minutes pasted from a wiki page, with its marker lines | the marker lines are not carried; the rest is a section like any other |
| The message says who was there, who led or who wrote | those lines are not carried; an edit of them alone changes only the notice's "edited at" |
| Someone deletes the meeting's page before minutes come | the minutes get a page of their day; the close (without the page) still puts their decisions and tasks into the lists |
| The wiki or Matrix is down, the bot restarts in the middle | everything is retried each minute from what was saved; the reaction comes at once, the reply after the write |
| A write lands and its answer is lost | the section is known as the bot's own at the next tick; nothing is written twice |
| A kitchen's minutes | the house reads the page (as its wiki minutes); the reply says so |

**Minutes from before the one-page minutes.** Until this version chat minutes were a document
of their own below the meeting's page ("<page title>: Chat minutes"). Those documents are not
touched by the bot any more: not written, not moved, not deleted. An edit of such a message
still reaches the lists, and its thread hears once that the document no longer follows.
`!minutes migrate` in an admin's direct chat with the bot lists what it would do (a dry run,
nothing is written); `!minutes migrate apply` does it, one filing at a time:

- a copy only the bot wrote (it still reads as the bot left it) becomes the section of the
  meeting's page, written from the messages as they read now, and the copy is then *archived*
  (restorable in Outline; never deleted). A copy filed by its day becomes that day's page
  itself (renamed, same document, same links);
- a copy people changed, an archived one, one whose meeting page is gone or already has a chat
  section: left exactly as it is and named in the answer, with its link, to be moved by hand.

Nothing is matched by title or date: a filing knows its copy and its meeting by their IDs. The
command can be run again at any time; what is done is skipped, what failed is tried again.

## 12. Limits

- A resident's message cannot be changed by the bot (Matrix). A change in the wiki therefore
  never shows in the message itself; the bot's reply and the page's notice say where the
  current text is.
- A change in the wiki is noticed within 15 minutes, not at once (Outline sends no event), and
  only for 30 days after the minutes' last change; later changes are seen when the message is
  edited again.
- The room message of *wiki* minutes follows the page with a delay (the page unchanged for an
  hour, seen at a 15-minute check) and for 30 days after the meeting or the last change
  followed; the page's notice gives the times. Topics moved on to the next page at the close
  are not moved again.
- Lines are compared by their words and signs. A person's change of formatting alone (bold, a
  list mark) in a line of the section is not told apart from Outline rewriting its Markdown, so
  a later edit of that line in the message replaces it.
- Two lines edited side by side in the message are carried over one by one only when their
  number stays the same; else they are one change, held up together when the wiki changed one
  of them.
- A done line in other words than the task's ("Done: tags ordered" for "Anna: order the name
  tags") closes nothing: tick the template's checkbox, or repeat the task's words.
- A meeting whose minutes are prose on the page, without a "Result:", a marker or a decision,
  counts as not written: it waits `wait_days` and is reminded once (`!minutes done` closes it).
- The result box of a page closed before this version, and one people changed, is not written
  anew when late minutes change.

## 13. Tests

The pure parts have table and property tests: `merge.rs` (changes on both sides, conflicts,
withdrawal, idempotency, Outline's rewriting, numbers corrected by their separators, 30 000
lines in linear time, 400 random histories of edits on both sides and 400 more with repeated
lines and Outline's Markdown, in which no line of a person is lost and nothing is written that
neither side wrote),
`record.rs` (full minutes with invented content and the same minutes written three other ways, a
wiki page, random text), `minutes.rs` (detection, days, conversion, the notice, and 3000 random
minutes whose untouched section reads exactly as the message), `page.rs`, `protocol.rs`,
`html.rs`. The flows run whole meetings against the fake wiki and chat (`chat_flow/tests.rs`):
take, edit, the same edit twice, older edits, withdraw, both sides changing, the same line
changed on both sides, a save in the wiki between the bot's read and its write or the close's,
a change noticed without an event, a dissolved section, a section without its end line, a rule
people put into a section, a page archived and restored, a section
copied by a person, rules, notices and code in a message, repeated lines, a message emptied and
filled again, a 64 KB message, round trips that must not grow the page, an archived, deleted or
restored page, lost answers and restarts (also of a withdrawal and of the migration),
the wiki or the room down, the close, late minutes and the result box, the migration, `quiet`,
`confidential`, pins, the template, `from_chat` off. The event reading runs on JSON events
(`main.rs`), among them an edit event of full minutes. Against a real Outline:
`chat_minutes_in_a_real_outline` (`--ignored`, `OUTLINE_IT_URL`, `OUTLINE_IT_KEY`): the section
written, found again, merged with a person's change and withdrawn, with Outline's own Markdown.
It has to pass against the deployed Outline version before this is deployed.
