# 📋 plenum-bot

Plenum pages in [Outline](https://www.getoutline.com): for every meeting of a plenum the bot
opens one page from the plenum's template in the wiki, where its topics are prepared and its
minutes written; `!top` from the chat adds a topic. Into the plenum's room it writes one
message by itself: that the meeting starts, with the link to its page. Afterwards it carries
the topics not reached onto the next page, copies every line starting with "Decision:" into
the plenum's decision list and, for a plenum that has it switched on, writes what was decided
into a box at the page's top; none of that is posted. Searching happens in Outline.
Several plenums (house, kitchens, a working group), each with its own room, collection and
Nextcloud calendar. Design: docs/PLENUM-PAGES.md. With `[minutes] from_chat` minutes posted as
a message in the room are taken into the wiki too (docs/CHAT-MINUTES.md).

A plenum may belong to a directory group (`group`): its room's members follow the group
(`[directory]`, `[members]`; `src/membership.rs`, house-infra docs/HOUSE-DIRECTORY.md),
and the group writes in its collection (`access`: `house` everyone writes, `members` everyone
reads and the group writes, `private` only the group; "everyone" is the house plenum's group
in the wiki, "In Outline": the house group). With `manage_room = false` on a plenum the
bot leaves its room's members alone: nobody is invited to it or removed from it (a room it
shares with another plenum too), the wiki still follows the group, and `!members` names the
room as not managed. Per managed room, from one read of the
directory:

- **invited**: each member's address: the account they *prefer* (`matrix.preferred` in the
  directory, one of their linked accounts), else their house account; once. Who leaves on their
  own is not invited again while the account stays theirs, a failed invitation is tried again a
  day later. While another account of the member is in the room (a handover is due) and the
  address is not, it is invited once more per handover, even if it was invited before
  (declined, or joined and left). Nobody is invited for a member whose preferred account
  cannot be used (not linked to them, or claimed twice);
- **kept**: one account per member, their address; while it cannot be used, every account the
  directory knows as theirs (the house account and their links). The house's bots and `keep`,
  and the room's admins (power level 100), always;
- **handed over**: a member's other accounts in the room once their address changed (the house
  account after they prefer a link, an older preference, a link an admin entered) stay until
  `handover_days` (7) after the bot first saw the address *joined* there, at most
  `handover_max_days` (30) after it first saw the change there (each at most 365); then they
  are removed like anyone else's (counted against the limit below, held the same way), with
  the reason "Ersetzt durch dein gewähltes Konto @… (`!link` im Direktchat mit mir)", but only
  while the address is in the room (joined, or invited): a handover never removes a member's
  last account there. When the address is neither (its invitation failed, or it declined or
  left after the handover's own invitation) the other accounts stay, and `!members` says why.
  Once per change the bot writes to the address (German: which account stays, which ones go
  by when, in which rooms, whether an invitation waits for it, and that `!link` changes it); if
  that fails, `!members` still lists it. A new change starts a new handover, and an account
  given up is invited again when it is preferred again;
- **removed**: everyone else (a kick; the bot never bans, deactivates or changes power levels);
- **left alone**: an account two people claim, in a room where one of them belongs (neither
  invited nor removed); where none of them belongs it goes like anyone else's. The admins hear
  of each such account once (who claims it).

Nothing changes while the directory cannot be read or its last good read is older than
`[directory] stale_after_minutes` (60), nor when the house plenum's group (access `house`, e.g.
`residents`) exists with nobody in it; a room whose group the directory does not know (a wrong
name in the config, or a deleted group) is left as it is and counts as failing in the bot's
status. More removals in one room than 20 % of its people (at least 2) are held: invitations
still go out, the admins hear of it once per plan in their direct chats with the bot, with the
plan's digest (8 hex digits over its accounts), and `!members confirm <plenum key|room ID|alias>
<digest>` there carries that very plan out once and answers with the accounts it removed;
another digest (or none) confirms nothing and shows the plan held and its digest (a changed plan
is held anew; a plan that shrinks within the limit goes by itself). The admins also hear once
about a member whose preferred account cannot be used (not linked to them, claimed twice),
about an account two people claim, and about a deactivated person removed from a room (their
Matrix account is still active: offboarding is a human step). They get one list of everyone who
cannot be invited (their username and the rooms they would be invited to) and again whenever
someone is added to it. What the bot keeps per person (notices, handovers, stays) is keyed by
the username, which never changes, not by the directory's id. Every notice's transaction key
names its episode (the hold's digest and since when, or the day it was found): the homeserver
drops a key it has seen before, so a recurring notice would otherwise be lost. Only who lives here counts in a team's group: a plenum with access `members` or
`private` requires the house plenum's group by default (`require_group`, `""` for none), so a
former resident still in a kitchen's group is neither kept nor invited. The directory is the
house directory's contract v1 (`GET /v1/snapshot`, full view: people with their Matrix
accounts; mxbot-common `directory`); its token (`DIRECTORY_TOKEN`) must also be allowed to
write the links (`PUT /v1/people/{id}/matrix`).

**Subtenants.** People who live here for a while (house-infra's `subtenants` group,
docs/HOUSE-DIRECTORY.md) get their own kitchen and nothing of the house plenum. With
`[members] subtenant_groups = ["subtenants"]` a kitchen (access `members`) that requires the
house plenum's group takes its members in one of these groups too: they are invited at their
address (may link accounts with `!link`, as members of a managed group, also while they are only in `subtenants` and their kitchen's group comes
later), kept, and removed once they are in neither (moved out to
`former-residents`). The house plenum's room follows its own group (`residents`) alone, and a
private plenum (finance) keeps requiring the house's group only, so subtenants are never
invited there; who is invited there by hand is removed. A subtenant group the directory does
not know leaves the kitchens' rooms alone and counts as failing, as any unknown group. Their
calendars: a kitchen's is edited by its group and read by the house group (`residents`), the house plenum's
by the house group only, so a subtenant edits their kitchen's calendar and sees no other
(`calendar.rs`). Unset (the default): only the house plenum's group counts, as before.

**The end of a stay.** An admin may set `stay_until` ("YYYY-MM-DD") on anyone in the directory, typically a subtenant. The admins hear of
it in their direct chats with the bot `[members] stay_reminder_days` (14, 1–365) before it, on
the day (or the day after, when the bot was down that day), and once more when the person
still lives here more than a day after it ("overdue"); each once per person and date (kept in
`store/state.json`, `stays`, so a restart tells nothing twice), only the stage it is in now
(a reminder missed while the bot was down is not sent late). A changed date starts again; a
removed date, a deactivated or a deleted person is forgotten. The day is the bot's
(`[defaults] timezone`). `!members` lists the stays that end within those days and the overdue
ones. A stay is over once the person is in none of the living groups (the house plenum's group
and `subtenant_groups`; moved out to `former-residents`, their user still active): no reminder,
not listed. Nothing else follows from it: nobody is locked out or removed; the directory's groups
decide that.

**Linking another account** (`linking.rs`). The links live in the house directory and only this
bot writes them. All of it happens in a private chat with the bot (just the two, encrypted;
while the server cannot say, a little later; anywhere else it says where):

| Command | From | What |
|---|---|---|
| `!link` | any of the person's accounts | what is linked, where they are invited, the open request |
| `!link @them:other.server` | the house account | asks that account (a new private chat) to confirm |
| `!link confirm <username>` / `!link decline <username>` | the asked account itself | links it (the house account hears of it) / refuses |
| `!link cancel` | the house account | withdraws the open request |
| `!link prefer [@account\|house]` | the house account or a linked one | where the bot invites and writes to them (alone: the account it is written from) |
| `!link remove @account` | the house account or a linked one | unlinks it (preferred: back to the house account) |

The house account names the person: the homeserver vouches for the sender, its localpart is the
username. Only active people in the groups whose rooms the bot manages may link. One open
request per person (a new one replaces it), 30 minutes to confirm; at most 5 requests per
person a day, 3 a day to one account (whoever asks), 30 an hour in all; an account that
declined is not asked again by the same person that day. Refused: an account on the house's
server, one linked to anyone else (the directory refuses it too: 409), more than 10 links. The
message to the other account names only the username, never the name people edit themselves.
Requests are kept in memory only: a restart forgets them (the person asks again).

Admins, in their direct chat with the bot (no confirmation): `!link set <username> <account>`,
`!link unset <username> <account>`, `!link prefer <username> <account>|house`.

**Who may open a direct chat with the bot**: the admins, `[security] allowed_inviters` and
members of `dm_rooms` as before, and with `[directory]` also every account the directory
recognises as an active person's in the groups whose rooms the bot manages (house account and
links, while the bot's last read is fresh; not a guest's or a former resident's). An account
asked to confirm a link is in a chat the bot opened. Such a chat is kept only
while it is the bot and that account alone, encrypted; a non-admin can only use `!link` in it.
Direct-chat invites that came while the bot was down wait for its first read of the directory
instead of being rejected. The bot's own room (where `!plenum` shows every plenum) is known by
its room ID, which the bot asks its own homeserver for (the alias `#<bot localpart>:<server>`),
never by the alias a room names itself: anyone who makes a room can set that.

The dates are the plenum's Nextcloud calendar (`[calendar]`; one per plenum, `plenum-<key>`,
owned by the bot's own Nextcloud account, which makes it and shares it by `access`: the house
group writes the house's, a group writes its own and the house reads it, a private one only
its group; `readers` such as calendar-bot read every one that is not private). People make,
move, cancel and repeat meetings there; the bot reads it every `refresh_minutes` over CalDAV.
A meeting is the calendar's occurrence, found again by its ID (UID, for a series with its
original date): moved, it keeps its protocol (renamed, announced again); gone before it began,
it is cancelled (said once in the room). A room that knew the old date (or that it was
cancelled) is told at once when it moves or comes back. While the calendar cannot be read, or
answers anything but a WebDAV multistatus, nothing changes; a calendar the bot had to make
anew is read one round later. Calendar times are read in `[defaults] timezone`, whatever the
container's `TZ`.

## Commands (in a plenum's room)

| | |
|---|---|
| `!plenum` | next date and the page's link |
| `!top <topic>` | a topic onto the next page (the first line its title, the next ones what it is about; waits for the page if it is not open yet) |
| `!minutes done` | close the protocol now (decisions, the result box); nothing else on its line. While the meeting is on only `organizers` and the admins; after its end everyone (or `organizers` only, if set) |
| `!minutes confidential` | nothing from this meeting's page comes into the chat, no link either (see below) |
| `!minutes link` | the link to it when the meeting starts, nothing else |
| `!minutes full` | the link, and `!minutes template` names the page's topics and open tasks (the default) |
| `!top` as a reply | the message it answers is the topic (by its author) |
| 📌 on a message | the same as `!top` as a reply to it, answered in reply to the message (`[topics] pin_reaction`, on by default). Not on the bot's own messages, only on text; a second 📌 or `!top` for the same message adds nothing (a second 📌 gets no answer). Taking the 📌 back takes nothing back, as deleting a `!top` does not |
| `!minutes` as a reply | the message it answers is the minutes (with `[minutes] from_chat`; below); `!minutes <day>`: of that day's meeting, also to move filed minutes (for the same people as `undo`) |
| `!minutes`, a line break, the minutes | the same in one message |
| `!minutes undo` | as a reply, or for your latest: not the minutes after all (its sender, who filed it, the organizers, the admins) |
| `!minutes template` | the fill-in template for minutes in the chat |
| `!plenum settings` | the plenum's own settings: `page_days`, `page_after` |
| `!plenum set <name> <value>`, `!plenum reset <name>` | change one, back to the default (the `organizers`; without any, everyone in the room; admins always; 10 a day per person, 30 per plenum); a number may have its own unit only (`30 min`, `3 days`) |
| `!plenum help` | this list |

In an admin's direct chat with the bot: `!plenum` (every plenum), `!members` (the held
removals and their digests, the running handovers and their end dates, the stays that end soon
or are overdue), `!members confirm <plenum key|room> <digest>`, `!link set|unset|prefer
<username> …`. Everyone, in a direct chat: `!link` (above).

Several plenums in one room: the key goes along, `!top kitchen-floor-1 dishwasher` (in a room
with one plenum its key is no key: `!top house rules` is the topic "house rules"). Commands
older than 15 minutes (sent while the bot was away) are left alone, except `!top` and 📌: a
topic sent up to a day before the bot reads it (at its start, or from a gap in its sync) is
taken, and the answer says for which meeting. `!minutes`
alone (no reply) is the overview, as `!plenum`.

## Minutes from the chat

With `[minutes] from_chat = true` (off by default; docs/CHAT-MINUTES.md): a message whose first
line starts with "Protokoll", "Plenumsprotokoll", "Minutes" or "Protocol" and a few more (short,
no question, with more lines after it or a labelled line), or one someone answers with
`!minutes`, is written onto the meeting's page as a section
(one page per meeting; a day in its first two lines picks the
meeting, else the latest one that began in the last 21 days, else it gets a page of its day). An
edit of the message by its sender is carried into the section, a deletion or `!minutes undo`
withdraws it; what people change in the section in the wiki stays (the bot merges line by line
and never overwrites a line a person changed), and the page then counts as the current text. Lines that start
with a marker (✅ ❌ 🤝 ⏳ ➡️ ❓ ℹ️) or a label (Decision/Beschluss, Task/Aufgabe,
Postponed/Vertagt, Done/Erledigt and a few more, in German and English; also checkboxes) go into
the decision list and the open tasks; minutes without them are filed as text. The bot takes
them in silence: no reaction, no reply, no pin. `!minutes` as a reply to a filed message says
what became of it (where it is, what was read, lines that stayed as people changed them);
minutes that were not taken, and changes that could not be carried over, go to the log and
to the admins' own chats. A meeting whose page has no result waits `wait_days` (7) for minutes
from the chat instead of closing empty; minutes close it once they have been quiet for an
hour, and then only the topics a "Postponed:" line names move on. A fill-in template
("<Name>: Chat template" in the wiki, English, editable) is given on `!minutes template`.
Nothing of the minutes is posted back into the room. Kept in `store/minutes.json`.

## The page

The default template (`protocol::DEFAULT_TEMPLATE`, docs/PLENUM-PAGES.md §4): the date, the
line where the result goes ("➕ The bot writes the result here after the plenum (please leave
this line)."), "## Topics" with a short help (`:::info`,
never read) and the line topics from the chat go above ("➕ Topics from the chat are added above
this line (please leave it)."), "## Tasks" with the open ones. A template in German keeps the
two ➕ lines word for word. A topic is a heading under "Topics" (the first heading's level is the
topics' level; deeper ones belong to a topic) up to a heading "Tasks"/"Aufgaben"/"Open tasks";
what it is about stands below "**Background**", what came of it below "**Outcome**" (also
"Result:", "Ergebnis:", "Fazit:"; docs/PLENUM-PAGES.md §16 has every word and way of writing
that is read). `src/page.rs` reads it:

- **decided**: a decision in the topic ("✅ …", "Decision:", "Approved:", "Beschluss:", a list
  under "Decisions:", also "Outcome: ✅ …");
- **discussed**: something below "Outcome", or a marked line, no decision;
- **not reached**: nothing below "Outcome" (or only "⏳ …", "Postponed: …"), and **no result
  written**: no such label and no decision. Both are carried onto the next page (with their
  preparation, a line where they come from, open checkboxes as plain points, mentions as
  names);
- **to check**: two labels of the result (not carried, named in the result box).

The page opens, once the plenum's previous meeting is closed or past its closing time
(`end + close_after_hours`): with `[pages] page_after_days` N (the room's `page_after`) on the
N-th day after that meeting (0: right then), however far its own meeting is; without it (and
for a first meeting) `prepare_days` (the room's `page_days`) before its meeting. A day before
it opens anyway (two meetings close together). An open page whose calendar event got another
ID (a series changed "this and all future") keeps its meeting, and so does a date with a
`!minutes confidential|link` of its own and no page yet; an event entered twice is one
meeting (docs/PLENUM-PAGES.md §4.1). The open pages are pinned in the collection and unpinned
when closed or cancelled (§6.1; needs `pins.*` in the key).

At close: the topics not reached go into the state (`open_topics`) and from there into the next
page that is open (above its marker, else above its "Tasks" heading, else at the end), and are
dropped from the state once a later read shows their heading there (compared without
emphasis or escapes: Outline 1.12 drops the escape of `_`), or, written there and still not
among its topics at the next tick (a page without a "Topics" heading), with one warning; topics
put into a new page's text when it is made are dropped then. A meeting that receives a topic from
one shared less takes that publication. The result box (each decided topic with its decision,
discussed, on the next page, to check, tasks) replaces the result marker, once, and is checked
at the next tick before the close goes on (an API edit can be lost in a race with a browser's
save; after 3 attempts the close goes on without it); a page without the marker gets none. A
cancelled meeting's page gets "(cancelled)" in its title; after
its time all its topics move on and it is closed without anything else. Pages of the old
template (no "Topics") get agenda lines from `!top` as before.

The bot makes no PDF of a page (removed on 2026-12-03): the page in the wiki is the minutes.
A page closed before keeps its file and the line that links it ("The minutes as a PDF:"),
untouched. A `[pdf]` table still in the config is accepted and ignored, with one warning at
the start.

## What goes into the chat

One message by itself (docs/quiet-plenum/IMPLEMENTATION.md): when a meeting starts,

> ⏰ **[House plenum](https://wiki.example.org/doc/…)** starts at 19:00.

as formatted text with the plenum's name as the link to the meeting's page, and as plain text
with the address after it (`⏰ House plenum starts at 19:00. https://…`); it pings nobody. Sent
at the start and up to ten minutes after it ("started at 19:00" from the second minute on); a
meeting the bot gets to later is not announced (a warning in the log). A page that is not
there five minutes after the start (the wiki is down) is left out of the message. A meeting
moved in the calendar is told at its new start, a cancelled one never.

Nothing else is sent into a room unasked: no page announcement, reminder, template, nudge,
summary, minutes, closed note, reaction, pin, edit or receipt. What the bot answers to a
command (`!plenum`, `!top`, `!minutes …`, `!members`, 📌 on a message) is sent as before, and
members are invited and removed as before. What needs someone's attention (minutes not taken,
a result box left to people, a room that refuses the message) is in the log and, once each,
in the admins' own chats.

The `Chat` port of the engine (`src/engine.rs`) has one method that writes into a room,
`announce_start`; answers to commands are returned to `main.rs`, which sends them. Settings
from before that only steered the old messages are still read and named once at the start
(`[defaults] remind_minutes`, `[[plenum]] remind_minutes`, `[pages] messages` and per plenum,
`[minutes] nudge_days`, `pin`, `template`); in the rooms, `!plenum set` knows `page_days` and
`page_after`. `[pages] room_settings = false` (or per plenum) keeps a room from changing its
settings. The rooms' values are kept in `store/settings.json`.

Publication:

Per meeting, set in its room; for a plenum by `publication` in its `[[plenum]]` (default
`[defaults] publication`, `full`). The minutes are made, filled from `!top`, closed, filed
and their decisions listed in the wiki the same way in every mode; only what the room gets
differs:

| | `full` (default) | `link` | `confidential` |
|---|---|---|---|
| the start's message | with the link | with the link | when, no link |
| answer to `!top`, `!plenum`, `!minutes` | with the link | with the link | without it |
| `!minutes template` | with the page's topics and the open tasks | without them | without them |

`!minutes confidential|link|full` is for the meeting whose page is open (it began and is not
closed yet), else the next one; another one by its day, `!minutes confidential 14.11.` (also
`14.11.2026`, `2026-11-14`, and `14.11. 19:00` when two are on one day). The answer names the
meeting. Everyone in the room may share less; sharing more again is for the `organizers`, the
admins and whoever set it. The setting is saved with the meeting before the answer, kept when
it moves in the calendar, and read when the start's message is sent. What went out already
stays (a start's message with the link, say); a closed meeting cannot be changed any more.
Open tasks of a meeting that was not shared in full stay out of what `!minutes template`
names for later meetings (as long as their text is unchanged). The overview in the wiki
marks such meetings.

## The result of a plenum

With `[pages.plenum.<key>] decision_summary = true` (off by default, per plenum) the close
writes what the meeting decided into a box at the top of its page, and nowhere else:

```
:::success
**Result of the plenum**

**Laundry room**

- ✅ We buy a dryer for about 1,000 €.
  - It goes into the third bathroom.
- ❌ Rejected: a second freezer
:::
```

Only decisions (decided, compromise, rejected) with the lines that belong to them, in the
minutes' own words; no tasks, open questions, postponed topics, discussion or names of who
was there. No decision, no box. The box follows the minutes of the page and of the chat for
as long as the bot knows the meeting (the last 60 of a plenum): closed pages are read every
15 minutes for 30 days and once a day after that, and a change is written once it has stood
for an hour. The bot recognises its box by what it wrote (kept in the state, compared by
words and signs, so Outline's own spelling of the Markdown is no change); a box people
changed or removed is theirs from then on: never overwritten, said once to the admins.
Details, guarantees and limits: docs/quiet-plenum/IMPLEMENTATION.md.

## In Outline

Per plenum, in its collection: "<Name>: Overview" (the bot writes it anew when something
changes: next dates, how to bring in a topic, the calendar link, open tasks, latest
decisions), "<Name>: Rules" (what holds now; people keep it), "<Name>: Template" (the
template, created on first use, editable; `{{plenum}}`, `{{weekday}}`, `{{date}}`, `{{time}}`,
`{{iso_date}}` are filled in, `{{open_tasks}}` takes the open tasks of the last protocol),
"<Name>: Decisions" (the decisions, newest at the bottom) and "<Name>: Minutes" with one
"<Name> YYYY-MM-DD" per meeting below it. With `[minutes] from_chat` also "<Name>: Chat
template" (the fill-in template for chat minutes, in a code block; its `{{topic}}` block is
written for each topic of the open page and `{{open_tasks}}` takes the open tasks, for a
meeting shared in full),
and chat minutes as a section of their meeting's page (without a meeting: a page of their day
below "<Name>: Minutes"). The collection's access is checked every hour and
put back if changed. Open tasks of a closed protocol also go into the next one when that was
made already (meetings close together). A closed page stays the minutes: for 30 days what
people change on it later reaches the decision list, the open tasks and the result box (after
those 30 days it is still read once a day). Pages from the template of before 2026-11-07 have the
line "➕ New items from the chat (!top) go here." for chat items; it is still found.

A plenum's collection and documents are found again by their IDs: when its name changes, they
are renamed, not made anew. A document that still has the bot's text gets the bot's newest
one: nobody changed it since the bot made it, it has the text the bot wrote last (its
fingerprint in the state), or one of the bot's earlier versions (`src/former.rs`: the old
template and example minutes). Compared by letters and digits only, as Outline gives the text
back in its own Markdown. A person's change keeps the document theirs. A private collection is only ever found by its ID, never taken over by its name.
An archived document (it refuses every write) counts as gone: a decision list or overview is made
anew, and an archived next page gets no carried topics or tasks (they wait for the page after).
A collection counts as gone only when Outline says so (404, or deleted); a refusal (403) is an
error, so a key that lost its access never makes a second collection.

**The house group** (2026-10-31, for subtenants): Outline 1.12.0 self-hosted has no guest role
(its Community plan refuses it), so a subtenant in the wiki is a member or viewer, and both read
every collection open to the whole workspace. With the house group (the house plenum's
`group`, `config::wiki_house_group`, given to `Outline::with_house_group` in main.rs) no
collection is open to the workspace: each is private, and the house group gets what "everyone"
got before: `house` read and write, `members` read (the plenum's group read and write, as
before), `private` nothing (taken away when a plenum becomes private). A plenum whose own group
is the house group gives it read and write (no read one hour, read and write the next). The
group gets it before the collection is made private, so who lives here never loses it on the
way; an existing collection is changed in place at the hourly check. While Outline has no group
of that name (house-infra's outline-roles makes it), nothing is opened: an existing collection
keeps its access (a private one stays private), a new one is made private (closed to the house
too until the group exists, then the next check gives it), a plenum made private is made
private; the log says so. Without a house plenum with a group: everything as before. There is
one house group: house plenums with different groups are refused at startup (give them the same
group, or all but one access `members`; before 2026-10-31 that was allowed when every other
plenum set its `require_group`). Tested against Outline 1.12.0
(`house_group_areas_in_a_real_outline`, below; house-infra stacks/outline README "Subtenants").

API key: the key of an Outline account of its own, as `OUTLINE_API_KEY`, with the scopes
`documents.* collections.* pins.* groups.list auth.info` (stored by Outline as
`/api/documents.*` and so on; `attachments.*` and `files.*` were for the PDF and are not
called any more, a key that still has them works). A member is enough: it creates its collections itself and is
their admin (tested against Outline 1.11.0, 2026-10-20, and 1.12.0, 2026-10-31). In house-infra
the account and key come from stacks/outline (outline-roles, outline-keys).

## Robustness

`store/state.json` records every step of every meeting when it is done; messages carry a
transaction ID saved before sending; the protocol's ID is chosen and saved before it is
created. A restart at any point neither repeats nor skips a step; a step whose state cannot
be saved stops before its side effect. A failing meeting is retried
every minute and holds up no other.

Matrix events come through mxbot-common's inbound pipeline: each is handled once (its ledger
`store/inbound.sqlite3` holds event IDs and states, no content), one room's in order and rooms
side by side, never in the sync loop; one a stop cut off is handled at the next start, and one
that arrived without its room key when the key comes (up to an hour). `plenum-bot
--healthcheck` answers the container's health check.

The bot never rewrites a page people write in: a topic or the result box replaces only a marker
line (Outline's `patch`; a missing text, 404 before and 400 in Outline 1.12, means "not there"),
everything else is appended. Outline's Markdown does not survive a full rewrite of every text (a
literal `[x]` comes back as a checkbox). Chat topics carry no checkboxes, no "Decision:" or
"Result:" of their own and no marker, and the agenda is never read as decisions. A Shift-Enter
line break (Outline's `\n` inside a line) splits a line when the page is read.

## Tests

```
cargo test
OUTLINE_IT_URL=http://localhost:3000 OUTLINE_IT_KEY=ol_api_… cargo test -- --ignored a_meeting_in_a_real_outline
```

The second runs a whole meeting against a real Outline (it creates a collection "IT <uuid>").
`chat_minutes_in_a_real_outline` (also `--ignored`, the same two variables) writes the section
of chat minutes onto a page, finds it again in Outline's own Markdown, merges an edit of the
message with a change a person made, withdraws it, checks the trash (a second delete from the
trash is "nothing to delete"),
and the chat template's code block. Without an Outline, `outline::http_mapping` checks how the
client reads Outline's answers (404, `deletedAt`, 403, 5xx, a body that is no JSON, another ID
than the one sent) against a local stub.
`house_group_areas_in_a_real_outline` (also `--ignored`) sets up a house plenum, a kitchen and
the finance group first open to the workspace, then with the house group, and checks each
collection's access and groups; it needs an admin's key (`OUTLINE_IT_ADMIN_KEY`) and the
groups in Outline (`OUTLINE_IT_HOUSE_GROUP`, `OUTLINE_IT_KITCHEN_GROUP`,
`OUTLINE_IT_FINANCE_GROUP`).
