//! What minutes say, read as a document (docs/CHAT-MINUTES.md §5): one reader for minutes
//! posted in the chat and for a page written in the wiki, so the way minutes came never
//! changes how they are read.
//!
//! The text is parsed as Markdown (pulldown-cmark): headings, paragraphs, lists (nested),
//! emphasis and code are the document's structure, not patterns of characters. Each line of it
//! is then one of:
//!
//! - a **topic**: a heading, a line in bold, a short line ending with a colon, or a list item
//!   with points below it (nested topics: the innermost names what is below it);
//! - a **label** that opens a section ("Outcome", "Beschlüsse:", "Action items", "Agenda",
//!   "Next plenum", German and English, a typo of one letter forgiven);
//! - an **item** with a marker (✅ ❌ ⏳ 🤝 ➡️ ❓ ℹ️, a checkbox) or a label before a colon
//!   ("Beschluss: …", "Task: …");
//! - text, which is an entry of the open section or nothing.
//!
//! Only what a person marked is read: a line is a decision when it says so, never because of
//! where it stands or what it sounds like. A topic may have several outcomes of different kinds
//! (one installation approved, the others deferred), each an item of its own. Nothing is
//! dropped from the minutes for not being understood: this module only reads; the text in the
//! wiki is the whole message.

use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::state::Read;

/// Where the text comes from: chat Markdown (a line break is a line, an empty line a gap) or
/// Outline's Markdown (each line a paragraph; an empty paragraph, `\`, is a gap; Shift-Enter
/// is a literal `\n`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Chat,
    Wiki,
}

/// What an item is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Decided: ✅, "Decision:", "Beschluss:", "Approved:" …
    Approved,
    /// 🤝, "Compromise:", "Kompromiss:".
    Compromise,
    /// ❌, "Rejected:", "Abgelehnt:".
    Rejected,
    /// ⏳, "Postponed:", "Vertagt:", "Verschoben:".
    Deferred,
    /// What was written as a topic's result without saying what kind ("Outcome", "Ergebnis").
    Result,
    /// ➡️, an open checkbox, "Task:", "ToDo:", "Aufgabe:".
    Task,
    /// A ticked checkbox (`- [x]`, ☑), "Done:", "Erledigt:".
    Done,
    /// ❓, "Open questions", "Offene Fragen".
    Question,
    /// ℹ️ ❗ 📢, "Info", "Wichtig".
    Info,
}

/// One thing the minutes say, under the topic it was written in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub kind: Kind,
    /// The innermost topic it stands under; None: outside every topic.
    pub topic: Option<String>,
    /// As written, without its marker or label.
    pub text: String,
    /// Marked on its own line (a marker, "Label: …") rather than collected by a section
    /// ("Decisions:" and its points): only then does its topic say what it is about (a
    /// section after all topics, as old templates have it, is about none of them).
    pub marked: bool,
}

/// What a text says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Record {
    pub items: Vec<Item>,
    /// The topics, in order (each once).
    pub topics: Vec<String>,
    /// The agenda's points, when the minutes have an agenda.
    pub agenda: Vec<String>,
    /// What the next plenum is to talk about.
    pub next: Vec<String>,
    /// Lines that are neither a heading, a label nor an empty marker: the minutes say
    /// something (an unfilled template has none).
    pub substance: usize,
}

/// A section a label opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Agenda,
    Next,
    /// Notes, discussion: read for marked items only.
    Notes,
    /// Attendance, facilitation, who wrote the minutes: not read (kept in the text).
    Admin,
    /// "Outcome", "Ergebnis": an unmarked line is a result.
    Outcome,
    Items(Kind),
}

/// The labels (lower case, as compared after [`normal`]). A word is added here only.
const LABELS: &[(Section, &[&str])] = &[
    (
        Section::Items(Kind::Approved),
        &[
            "decision",
            "decisions",
            "decided",
            "resolution",
            "resolutions",
            "agreed",
            "agreement",
            "consensus",
            "approved",
            "beschluss",
            "beschlüsse",
            "beschluesse",
            "beschlossen",
            "entscheidung",
            "entscheidungen",
            "entschieden",
            "einigung",
            "konsens",
            "angenommen",
            "zugestimmt",
            "genehmigt",
            "approval",
            "we decided",
            "we agreed",
            "it was decided",
            "decision made",
            "unanimous",
            "unanimously",
            "unanimously approved",
            "wir beschließen",
            "wir beschliessen",
            "wir haben beschlossen",
            "es wurde beschlossen",
            "einstimmig",
            "einstimmig beschlossen",
            "einstimmig angenommen",
            "mehrheitlich beschlossen",
            "mehrheitlich angenommen",
            "entschluss",
            "beschlussfassung",
            "agreements",
            "we have decided",
            "we have agreed",
            "it was agreed",
            "majority decision",
            "consensus decision",
            "motion passed",
            "motion carried",
            "motion approved",
            "proposal accepted",
            "proposal approved",
            "vereinbart",
            "vereinbarung",
            "vereinbarungen",
            "abgemacht",
            "geeinigt",
            "bewilligt",
            "wir haben entschieden",
            "es wurde entschieden",
            "wir haben vereinbart",
            "wir haben uns geeinigt",
            "mehrheitsbeschluss",
            "konsensbeschluss",
            "beschluss gefasst",
            "entscheidung getroffen",
            "antrag angenommen",
            "vorschlag angenommen",
            // (counterparts of "wir beschließen", "mehrheitlich beschlossen": §20)
            "we decide",
            "decided by majority",
            "passed by majority",
        ],
    ),
    (
        Section::Items(Kind::Rejected),
        &[
            "rejected",
            "declined",
            "not approved",
            "refused",
            "abgelehnt",
            "nicht angenommen",
            "verworfen",
            "denied",
            "turned down",
            "nicht genehmigt",
            "nicht zugestimmt",
            "zurückgewiesen",
            "abgewiesen",
            "keine zustimmung",
            "motion rejected",
            "proposal rejected",
            "decided against",
            "antrag abgelehnt",
            "vorschlag abgelehnt",
            "dagegen entschieden",
        ],
    ),
    (
        Section::Items(Kind::Deferred),
        &[
            "postponed",
            "deferred",
            "adjourned",
            "tabled",
            "carried over",
            "not reached",
            "vertagt",
            "verschoben",
            "nicht geschafft",
            "zurückgestellt",
            "zurueckgestellt",
            "aufgeschoben",
            "postpone",
            "wird vertagt",
            "vertagung",
            "put off",
            "not discussed",
            "postponed to next time",
            "postponed to next plenum",
            "postponed to the next plenum",
            "deferred to next plenum",
            "deferred to the next plenum",
            "wird verschoben",
            "nicht besprochen",
            "nicht drangekommen",
            "auf nächstes mal vertagt",
            "auf nächstes mal verschoben",
            "auf nächstes plenum vertagt",
            "auf nächstes plenum verschoben",
            // (counterparts of "postponement", "postpone": §20)
            "postponement",
            "vertagen",
        ],
    ),
    (
        Section::Items(Kind::Compromise),
        &["compromise", "compromises", "kompromiss", "kompromisse"],
    ),
    (
        Section::Outcome,
        &[
            "outcome",
            "outcomes",
            "result",
            "results",
            "ergebnis",
            "ergebnisse",
            "resultat",
            "resultate",
            "conclusion",
            "conclusions",
            "fazit",
            "outcome of the discussion",
            "result of the discussion",
            "ergebnis der diskussion",
        ],
    ),
    (
        Section::Items(Kind::Task),
        &[
            "task",
            "tasks",
            "to do",
            "to-do",
            "todo",
            "todos",
            "to-dos",
            "to dos",
            "todo's",
            "action",
            "actions",
            "action item",
            "action items",
            "next steps",
            "open tasks",
            "open tasks from the last plenum",
            "aufgabe",
            "aufgaben",
            "offene aufgaben",
            "zu tun",
            "zu erledigen",
            "nächste schritte",
            "naechste schritte",
            "wer macht was",
            "action point",
            "action points",
            "assignment",
            "assignments",
            "next step",
            "todo list",
            "to-do list",
            "who does what",
            "homework",
            "aktionspunkt",
            "aktionspunkte",
            "arbeitsauftrag",
            "arbeitsaufträge",
            "nächster schritt",
            "naechster schritt",
            "todo-liste",
            "to-do-liste",
            "hausaufgaben",
            "aufgabenverteilung",
            "zu machen",
            "new tasks",
            "open todos",
            "open action items",
            "neue aufgaben",
            "offene todos",
        ],
    ),
    (
        Section::Items(Kind::Done),
        &[
            "done",
            "completed",
            "finished",
            "erledigt",
            "fertig",
            "abgeschlossen",
            "completed tasks",
            "done tasks",
            "erledigte aufgaben",
            "gemacht",
        ],
    ),
    (
        Section::Items(Kind::Question),
        &[
            "open question",
            "open questions",
            "question",
            "questions",
            "open points",
            "open issues",
            "offene frage",
            "offene fragen",
            "frage",
            "fragen",
            "offene punkte",
            "offen",
            "unklar",
            "unresolved",
            "to clarify",
            "to be clarified",
            "zu klären",
            "zu klaeren",
            "klärungsbedarf",
            "rückfragen",
            "ungeklärt",
        ],
    ),
    (
        Section::Items(Kind::Info),
        &[
            "info",
            "infos",
            "information",
            "informationen",
            "important",
            "important notes",
            "important information",
            "wichtig",
            "wichtiges",
            "hinweis",
            "hinweise",
            "announcement",
            "announcements",
            "ankündigung",
            "ankündigungen",
            "mitteilungen",
            "fyi",
            "notice",
            "news",
            "neuigkeiten",
            "update",
            "updates",
            "bekanntmachung",
            "bekanntmachungen",
            "zur kenntnis",
            "reminder",
            "erinnerung",
            "termine",
        ],
    ),
    (
        Section::Notes,
        &[
            "notes",
            "note",
            "notizen",
            "notiz",
            "discussion",
            "diskussion",
            "details",
            "bericht",
            "report",
            "background",
            "hintergrund",
            "comments",
            "kommentare",
            "detailed minutes",
            "context",
            "kontext",
            "description",
            "beschreibung",
            "problem",
            "anliegen",
            "concern",
            "concerns",
            "bedenken",
            "arguments",
            "argumente",
            "pro",
            "contra",
            "pros",
            "cons",
            "pros and cons",
            "pro und contra",
            "proposal",
            "proposals",
            "vorschlag",
            "vorschläge",
            "antrag",
            "idea",
            "ideas",
            "idee",
            "ideen",
            "status",
            "sachstand",
            "stand",
            "ausgangslage",
            "situation",
            "summary",
            "zusammenfassung",
            "meinungsbild",
            "stimmungsbild",
            "erläuterung",
            "worum geht es",
            "what it is about",
            "motion",
            "motions",
            "anträge",
            "antraege",
            "opinions",
            "views",
            "meinung",
            "meinungen",
        ],
    ),
    (
        Section::Admin,
        &[
            "present",
            "attendees",
            "attendance",
            "participants",
            "absent",
            "excused",
            "not present",
            "facilitation",
            "facilitator",
            "moderation",
            "moderator",
            "minutes by",
            "minutes taken by",
            "minute taker",
            "protocol by",
            "protocol author",
            "anwesend",
            "anwesende",
            "anwesend waren",
            "anwesenheit",
            "teilnehmende",
            "teilnehmer",
            "abwesend",
            "abwesende",
            "nicht anwesend",
            "entschuldigt",
            "protokoll",
            "protokollant",
            "protokollantin",
            "protokoll von",
            "redeleitung",
            "datum",
            "date",
            "zeit",
            "time",
            "ort",
            "place",
            "location",
            "attending",
            "in attendance",
            "apologies",
            "facilitated by",
            "chaired by",
            "notes by",
            "notes taken by",
            "note taker",
            "minutes written by",
            "anwesend sind",
            "es fehlen",
            "moderiert von",
            "protokollführung",
            "protokollfuehrung",
            "protokollführer",
            "protokollführerin",
            "schriftführer",
            "schriftführerin",
            "gesprächsleitung",
            "sitzungsleitung",
            "protokoll schreibt",
            "protokoll geschrieben von",
        ],
    ),
    (
        Section::Agenda,
        &[
            "agenda",
            "tagesordnung",
            "tagesordnungspunkte",
            "tops",
            "themen",
            "topics",
            "ablauf",
            // the list of points people write down first
            "top punkte",
            "top-punkte",
            "toppunkte",
            "tops heute",
            "heutige tops",
            "themen heute",
            "heutige themen",
            "themen für heute",
            "themenliste",
            "heutige tagesordnung",
            "agenda items",
            "agenda today",
            "today's agenda",
            "todays agenda",
            "topics today",
            "today's topics",
            "todays topics",
        ],
    ),
];

/// The labels that are one when they stand on a line of their own without a colon, bold or a
/// heading ("Outcome", then the result below it): names of a section only. Not a word that
/// is a remark by itself ("Vertagt", "Einstimmig", "Erledigt", "Offen"): what follows such a
/// line is not what it is about.
const ALONE: &[&str] = &[
    "outcome",
    "outcomes",
    "result",
    "results",
    "ergebnis",
    "ergebnisse",
    "fazit",
    "conclusion",
    "conclusions",
    "background",
    "hintergrund",
    "context",
    "kontext",
    "discussion",
    "diskussion",
    "notes",
    "notizen",
    "summary",
    "zusammenfassung",
    "proposal",
    "vorschlag",
    "concerns",
    "bedenken",
    "decision",
    "decisions",
    "beschluss",
    "beschlüsse",
    "beschluesse",
    "entscheidung",
    "entscheidungen",
    "task",
    "tasks",
    "todo",
    "todos",
    "to-do",
    "to-dos",
    "to dos",
    "action items",
    "next steps",
    "aufgabe",
    "aufgaben",
    "nächste schritte",
    "open questions",
    "questions",
    "offene fragen",
    "fragen",
    "agenda",
    "tagesordnung",
    "tops",
    "resultat",
    "resultate",
    "resolutions",
    "agreements",
    "vereinbarungen",
    "action points",
    "aktionspunkte",
    "open tasks",
    "offene aufgaben",
    "todo list",
    "to-do list",
    "todo-liste",
    "to-do-liste",
    "arbeitsaufträge",
    "who does what",
    "wer macht was",
    "naechste schritte",
    "open points",
    "offene punkte",
    "assignments",
    "tagesordnungspunkte",
    "themen",
    "topics",
    "top punkte",
    "top-punkte",
    "themen heute",
    "heutige themen",
    "agenda items",
];

/// Words that say "not now" without being a label: as all a result says ("Outcome: next
/// time", "Ergebnis: später, wenn mehr da sind") they put the topic off ([`puts_off`]). With
/// a colon after them they say something else as often ("Nächstes Mal: bitte Tassen
/// mitbringen", "Später: Kuchen in der Küche"), and after a topic too ("Kosten: noch
/// offen"), so there they are read for nothing.
const LATER: &[&str] = &[
    "next time",
    "on hold",
    "nächstes mal",
    "naechstes mal",
    "offen geblieben",
    "delayed",
    "later",
    "not decided",
    "no decision yet",
    "undecided",
    "to be continued",
    "später",
    "spaeter",
    "noch nicht entschieden",
    "nicht entschieden",
    "unentschieden",
    "wiedervorlage",
    "bleibt offen",
    "noch offen",
    "next plenum",
    "nächstes plenum",
    "naechstes plenum",
    "beim nächsten mal",
    "beim nächsten plenum",
    "next meeting",
    "not yet",
    "not yet decided",
    "noch nicht",
    "pending",
    "still pending",
    "ausstehend",
    "steht aus",
    "steht noch aus",
    "still open",
    "open",
    "offen",
    "wird fortgesetzt",
    "fortsetzung folgt",
    "to be discussed",
    "to be discussed again",
    "nochmal besprechen",
    "wird nochmal besprochen",
    "no time",
    "no time left",
    "out of time",
    "ran out of time",
    "keine zeit",
    "keine zeit mehr",
    "zeit reichte nicht",
    "skipped",
    "übersprungen",
    "verzögert",
    "tbd",
    "tba",
    // (the counterparts each language lacked: HANDOFF-OPUS.md §20)
    "no decision",
    "keine entscheidung",
    "noch keine entscheidung",
    "zu besprechen",
    "noch zu besprechen",
    "pausiert",
    "auf eis gelegt",
    "on ice",
    "nächstes treffen",
    "nächste sitzung",
    "remains open",
    "left open",
    "at the next meeting",
    "at the next plenum",
    "nicht behandelt",
    "not dealt with",
    "nicht dazu gekommen",
    "didn't get to it",
    "did not get to it",
];

/// Words before or after a word of postponement that say it happened once more ("erneut
/// vertagt", "postponed again"): the text still says only "not now".
const AGAIN: &[&str] = &[
    "wieder",
    "erneut",
    "nochmal",
    "nochmals",
    "noch mal",
    "abermals",
    "again",
    "once again",
    "once more",
];

/// The labels that are one only when they stand alone, above a list ("Next steps:" and the
/// points below it): with text after the colon they say other things as often ("Next steps:
/// see you in January").
const ALONE_ONLY: &[&str] = &["next steps", "nächste schritte", "naechste schritte"];

/// The labels of what a topic is about: a list under a label that stands below one of them
/// is a part of that ("Background", then "Decisions so far" and a list), no decision and no
/// task of this meeting. Not "Status", "Stand", "Sachstand", "Problem", "Situation",
/// "Anliegen": they head a report as often, after which "Beschlüsse:" and a list are this
/// meeting's (and nothing but the result's label would end them).
const ABOUT: &[&str] = &[
    "background",
    "hintergrund",
    "context",
    "kontext",
    "description",
    "beschreibung",
    "ausgangslage",
    "worum geht es",
    "what it is about",
];

/// What follows a word of postponement that says why or until when ("vertagt auf Januar",
/// "postponed until spring", "deferred to the next plenum"): then the text still says "not
/// now". Another word after it may make it a sentence about something else ("Verschoben
/// wurde das Regal").
const UNTIL: &[&str] = &[
    "auf", "aufs", "bis", "zum", "zur", "weil", "da", "wegen", "mangels", "aus", "to", "until",
    "till", "for", "because", "due", "since", "as",
];

/// What people write for "nothing" before they say why ("none yet, we wait for the
/// landlord", "keine, nur besprochen"): with a comma or the like after it, no entry. Not
/// "no"/"nein", which start a decision as often ("Nein, wir behalten die alte").
const NOTHING: &[&str] = &[
    "keine",
    "keiner",
    "keins",
    "nichts",
    "nix",
    "none",
    "nothing",
    "n/a",
    "tbd",
    "none yet",
    "nothing yet",
    "not yet",
    "noch keine",
    "noch keiner",
    "noch nichts",
    "noch nicht",
    "nobody",
    "niemand",
];

/// What follows "nothing" and a comma when the text goes on as a sentence: "Niemand, der
/// nicht hier wohnt, bekommt einen Schlüssel", "Nothing, except bikes, in the hallway".
const GOES_ON: &[&str] = &[
    "der", "die", "das", "den", "dem", "dessen", "deren", "wer", "was", "außer", "ausser", "ohne",
    "who", "that", "which", "whose", "except", "but", "without", "unless",
];

/// Words in a line of names that are no names ("alle außer Ben", "Anna und Ben", "Cara
/// later").
const WITH_NAMES: &[&str] = &[
    "und",
    "and",
    "sowie",
    "oder",
    "or",
    "plus",
    "alle",
    "all",
    "everyone",
    "everybody",
    "niemand",
    "nobody",
    "keiner",
    "none",
    "außer",
    "ausser",
    "except",
    "ohne",
    "without",
    "nur",
    "only",
    "später",
    "spaeter",
    "later",
    "früher",
    "frueher",
    "earlier",
    "teilweise",
    "zeitweise",
    "partly",
    "online",
    "remote",
    "entschuldigt",
    "excused",
    "krank",
    "sick",
    "u",
    "von",
    "van",
    "de",
];

/// Lower-case words with their umlauts and ß written as two letters ("nächstes" as
/// "naechstes", "beschließen" as "beschliessen"; a decomposed umlaut too): the two spellings of
/// a word are compared alike.
fn fold(words: &str) -> std::borrow::Cow<'_, str> {
    if words.is_ascii() {
        return std::borrow::Cow::Borrowed(words);
    }
    std::borrow::Cow::Owned(
        words
            .replace("a\u{308}", "ae")
            .replace("o\u{308}", "oe")
            .replace("u\u{308}", "ue")
            .replace('ä', "ae")
            .replace('ö', "oe")
            .replace('ü', "ue")
            .replace('ß', "ss"),
    )
}

/// Whether `words` (lower case) are one of `list`, in either spelling of an umlaut ([`fold`]).
fn listed(list: &[&str], words: &str) -> bool {
    let w = fold(words);
    list.iter()
        .any(|l| *l == w || (!l.is_ascii() && fold(l) == w))
}

/// [`LABELS`] with their words folded ([`fold`]), made once: they are compared with every
/// line.
fn folded_labels() -> &'static [(Section, Vec<String>)] {
    static FOLDED: std::sync::LazyLock<Vec<(Section, Vec<String>)>> =
        std::sync::LazyLock::new(|| {
            (LABELS.iter())
                .map(|(section, labels)| {
                    let words = labels.iter().map(|l| fold(l).into_owned()).collect();
                    (*section, words)
                })
                .collect()
        });
    &FOLDED
}

/// The section the words of a line are when they are one of [`ALONE`].
fn alone_section(words: &str) -> Option<Section> {
    listed(ALONE, words).then(|| exact_section(words)).flatten()
}

/// Item markers at the start of a line (variation selectors removed first). Not a coloured
/// circle (🔴 🟢): it is a status ("🔴 heating broken"), no decision.
const MARKERS: &[(Kind, &[&str])] = &[
    (Kind::Approved, &["✅", "✔", "✓", "👍"]),
    (Kind::Rejected, &["❌", "✖", "✗", "🚫", "⛔", "❎", "👎"]),
    (Kind::Deferred, &["⏳", "⌛", "⏸", "⏭", "🔜"]),
    (Kind::Compromise, &["🤝"]),
    // not "→" nor "->": people write them for "so" or "the result" ("→ zu teuer")
    (Kind::Task, &["➡", "👉", "☐", "🔲", "📌"]),
    // a ticked box, as the bot writes a page's done checkbox in a message (protocol.rs)
    (Kind::Done, &["☑", "☒"]),
    (Kind::Question, &["❓", "❔", "⁉", "🤔"]),
    (Kind::Info, &["ℹ", "❗", "❕", "‼", "⚠", "📢", "📣", "🔔"]),
];

/// The first-line words of minutes (`minutes::is_minutes` has the rule).
const TITLE_WORDS: [&str; 7] = [
    "plenumsprotokoll",
    "plenumprotokoll",
    "kurzprotokoll",
    "ergebnisprotokoll",
    "protokoll",
    "minutes",
    "protocol",
];

/// An entry at most this long.
const ENTRY_MAX: usize = 500;

/// A line longer than this is no topic, label or title.
const SHORT: usize = 80;

/// What people write under a label that has nothing (lower case, without punctuation).
const NO_ENTRY: [&str; 13] = [
    "keine",
    "keiner",
    "keins",
    "nichts",
    "nix",
    "none",
    "nothing",
    "nein",
    "no",
    "n/a",
    "entfällt",
    "/",
    "tbd",
];

/// The text for comparing: variation selectors, zero-width characters and no-break spaces
/// gone, white space single.
pub fn normal(text: &str) -> String {
    let t: String = text
        .chars()
        .filter(|c| !matches!(c, '\u{fe0f}' | '\u{fe0e}' | '\u{200b}' | '\u{feff}'))
        .map(|c| if c == '\u{a0}' || c == '\t' { ' ' } else { c })
        .collect();
    t.split(' ')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// A label's words: lower case, without emphasis, emoji, a trailing colon or a parenthesis
/// ("Aufgaben (bis nächstes Mal)"), dashes as spaces.
fn label_words(text: &str) -> String {
    let mut t = text.trim().to_lowercase();
    if let Some(open) = t.find('(') {
        if t.trim_end().ends_with(')') || t.trim_end().ends_with("):") {
            t.truncate(open);
        }
    }
    let t = t.replace(['–', '—'], " ");
    let t = t.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'');
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether `word` is `label` (of seven letters or more) with one letter dropped, one added or
/// two neighbours swapped, its first letter kept. A letter replaced is no typo here: it makes
/// other words ("Ausgabe" of "Aufgabe", "Geschlossen" of "Beschlossen"), and so does a letter
/// put in front ("Reinigung" of "Einigung").
fn one_typo(word: &str, label: &str) -> bool {
    let w: Vec<char> = word.chars().collect();
    let l: Vec<char> = label.chars().collect();
    if w.len() < 6 || l.len() < 7 || w.first() != l.first() {
        return false;
    }
    let same = w.iter().zip(&l).take_while(|(a, b)| a == b).count();
    if w.len() + 1 == l.len() {
        w[same..] == l[same + 1..]
    } else if w.len() == l.len() + 1 {
        w[same + 1..] == l[same..]
    } else {
        w.len() == l.len()
            && same + 1 < w.len()
            && w[same] == l[same + 1]
            && w[same + 1] == l[same]
            && w[same + 2..] == l[same + 2..]
    }
}

/// Whether a label's words name the next plenum: "Next plenum", "Nächstes Plenum – Agenda",
/// "Themen fürs nächste Plenum"; not another meeting ("Nächstes Treffen mit der
/// Hausverwaltung") nor a word that only begins so ("Nextcloud-Meeting").
fn names_next_plenum(words: &str) -> bool {
    const WHAT: [&str; 7] = [
        "plenum",
        "plenums",
        "agenda",
        "meeting",
        "tagesordnung",
        "treffen",
        "sitzung",
    ];
    const AFTER: [&str; 5] = ["agenda", "themen", "topics", "tagesordnung", "tops"];
    let ws: Vec<&str> = (words.split(' '))
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .collect();
    let next = |w: &str| w == "next" || w.starts_with("nächst") || w.starts_with("naechst");
    ws.len() <= 6
        && (1..ws.len()).any(|i| {
            next(ws[i - 1])
                && WHAT.contains(&ws[i])
                && ws[i + 1..].iter().all(|w| AFTER.contains(w))
        })
}

/// The section a label's words are, as written in [`LABELS`].
fn exact_section(words: &str) -> Option<Section> {
    let words = fold(words);
    (folded_labels().iter())
        .find(|(_, labels)| labels.iter().any(|l| *l == words))
        .map(|(section, _)| *section)
}

/// The section a label's words name: exactly (also numbered: "Decision 2"), as "next plenum"
/// ([`names_next_plenum`]), or with one typo ([`one_typo`]).
fn section_of(words: &str) -> Option<Section> {
    if words.is_empty() || words.chars().count() > 40 {
        return None;
    }
    if let Some(section) = exact_section(words) {
        return Some(section);
    }
    // "Decision 2", "Beschluss #1", "1. Aufgabe"
    let unnumbered = (words.split(' '))
        .filter(|w| {
            !w.trim_matches(['#', '.', ')', '('])
                .chars()
                .all(|c| c.is_ascii_digit())
        })
        .collect::<Vec<_>>()
        .join(" ");
    if unnumbered != words {
        if let Some(section) = exact_section(&unnumbered) {
            return Some(section);
        }
    }
    if names_next_plenum(words) {
        return Some(Section::Next);
    }
    let words = fold(words);
    (folded_labels().iter())
        .find(|(_, labels)| labels.iter().any(|l| one_typo(&words, l)))
        .map(|(section, _)| *section)
}

/// Whether a label's words are one that is a label only above a list ([`ALONE_ONLY`]), also
/// with one typo ("Nächste Schrite").
fn only_above_a_list(words: &str) -> bool {
    let w = fold(words);
    listed(ALONE_ONLY, words)
        || (exact_section(words).is_none() && ALONE_ONLY.iter().any(|l| one_typo(&w, &fold(l))))
}

/// `(kind, rest)` of a line that starts with an item marker.
fn marker(text: &str) -> Option<(Kind, &str)> {
    let t = text.trim_start_matches(['*', '_', ' ']);
    for (kind, marks) in MARKERS {
        for m in *marks {
            if let Some(rest) = t.strip_prefix(m) {
                return Some((*kind, rest.trim_start_matches(['*', '_', ' ', ':'])));
            }
        }
    }
    None
}

/// What a line of a page says by its marker (the same markers as in the chat): `(kind, text)`
/// of "✅ we buy one", "➡️ Ben: asks the landlord", "⏳ **Postponed:** the shelf" (emphasis
/// and a label after the marker dropped; a label of another kind decides). None: no marker,
/// or nothing after it (an unfilled template's "✅").
pub fn marked_line(line: &str) -> Option<(Kind, String)> {
    let t = normal(line);
    let (kind, rest) = marker(&t)?;
    let (kind, rest) = match inline_label(rest).or_else(|| loose_label(rest)) {
        Some((Section::Items(k), r)) => (k, r),
        Some((Section::Outcome, r)) => (kind, r),
        _ => (kind, rest.trim_end_matches(['*', '_']).trim().to_owned()),
    };
    entry(&rest).map(|t| (settled(kind, &t), t))
}

/// The kind of an item with this text: a decision whose text says only "not now"
/// ("Beschluss: vertagt", "Decision: postponed until spring", "Entscheidung: nächstes Mal,
/// wenn mehr da sind") decides nothing, it puts off.
fn settled(kind: Kind, text: &str) -> Kind {
    let decision = matches!(kind, Kind::Approved | Kind::Compromise | Kind::Rejected);
    if decision && puts_off(text) {
        Kind::Deferred
    } else {
        kind
    }
}

/// What a label that stands alone on its line opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heads {
    /// "Outcome", "Result", "Ergebnis", "Fazit": what came of a topic.
    Outcome,
    /// "Decisions", "Tasks", "Postponed" …: the points below it are of this kind.
    Items(Kind),
    /// The label of what a topic is about ("Background", "Hintergrund", "Context": [`ABOUT`]).
    Background,
    /// Another label that is read for nothing ("Discussion", "Agenda").
    Other,
}

/// What a line is when it is a label and nothing else: "Tasks:", "**Outcome**",
/// "#### Decisions", or the words of a section's name alone ("Outcome": [`ALONE`], only as
/// written; a heading, a line in bold and one with a colon with one typo too).
pub fn heads(line: &str) -> Option<Heads> {
    let t = normal(line);
    let t = t.trim();
    if t.chars().count() > SHORT {
        return None;
    }
    let heading = is_heading(t);
    let body = if heading {
        t.trim_start_matches('#').trim()
    } else {
        t
    };
    let bold = ["**", "__"]
        .iter()
        .any(|m| body.len() > 4 && body.starts_with(m) && body.ends_with(m));
    let colon = body.trim_end_matches(['*', '_', ' ']).ends_with(':');
    if body.trim_end_matches(['*', '_', ' ', ':']).contains(':') {
        return None;
    }
    // (a point of a list is a label only when it is written as one: "- Tasks:", "- **Tasks**")
    let item = crate::protocol::strip_list_marker(body).1.len() != body.len();
    if item && !(bold_item(body) || colon) {
        return None;
    }
    let words = label_words(&body.replace(['*', '_'], ""));
    let section = if heading || bold || colon {
        section_of(&words)
    } else {
        alone_section(&words)
    }?;
    Some(match section {
        Section::Outcome => Heads::Outcome,
        Section::Items(kind) => Heads::Items(kind),
        _ if listed(ABOUT, &words) => Heads::Background,
        _ => Heads::Other,
    })
}

/// Whether a list item's text is all in bold ("- **Tasks**").
fn bold_item(line: &str) -> bool {
    let rest = crate::protocol::strip_list_marker(line).1.trim();
    ["**", "__"]
        .iter()
        .any(|m| rest.len() > 4 && rest.starts_with(m) && rest.ends_with(m))
}

/// What a line says by its marker or by its label: "✅ we buy one", "Decision: we buy one",
/// "ToDo: Ben asks", "[Decision] we buy one", and each of them after a label of the result
/// ("Outcome: ✅ we buy one", "Result: Decision: we buy one"). None: neither, or nothing
/// after it.
pub fn line_item(line: &str) -> Option<(Kind, String)> {
    if let Some(found) = marked_line(line) {
        return Some(found);
    }
    let t = normal(line);
    match inline_label(&t).or_else(|| loose_label(&t))? {
        (Section::Items(kind), rest) => entry(&rest).map(|text| (settled(kind, &text), text)),
        (Section::Outcome, rest) => said_in_outcome(&rest),
        _ => None,
    }
}

/// The marked or labelled thing a result's text is ("✅ we buy one" after "Outcome:").
fn said_in_outcome(rest: &str) -> Option<(Kind, String)> {
    if let Some(found) = marked_line(rest) {
        return Some(found);
    }
    match inline_label(rest).or_else(|| loose_label(rest))? {
        (Section::Items(kind), text) => entry(&text).map(|text| (settled(kind, &text), text)),
        _ => None,
    }
}

/// The text after a label of the result at the start of a line ("Outcome: we talked"),
/// empty for the label alone ("**Outcome**", "Ergebnis:").
pub fn outcome_label(line: &str) -> Option<String> {
    if let Some(found) = heads(line) {
        return (found == Heads::Outcome).then(String::new);
    }
    let t = normal(line);
    match inline_label(&t).or_else(|| loose_label(&t))? {
        (Section::Outcome, rest) => Some(rest),
        _ => None,
    }
}

/// Whether a text is an entry: not empty, a lone dash or a word for "nothing" ("keine").
pub fn is_entry(text: &str) -> bool {
    entry(text).is_some()
}

/// Whether words are a label of postponement, as written ("vertagt", "postponed", "not
/// reached").
fn says_postponed(words: &str) -> bool {
    exact_section(words) == Some(Section::Items(Kind::Deferred))
}

/// Whether a text is a word for "not now" and nothing else ("vertagt", "Postponed.",
/// "next time", "später": the labels of postponement and [`LATER`]).
pub fn only_postpones(text: &str) -> bool {
    let words = label_words(&normal(text).replace(['*', '_'], ""));
    says_postponed(&words) || listed(LATER, &words)
}

/// Whether a text says "not now": a word for it and nothing else ([`only_postpones`]), a
/// label of postponement and then why or until when ("vertagt, zu wenige da", "Vertagt auf
/// Januar", "postponed until spring"), or one of [`LATER`] and then, after a comma or the
/// like, why ("nächstes Mal, wenn mehr da sind"). A topic whose result says this comes onto
/// the next page; a decision that says it decides nothing.
pub fn puts_off(text: &str) -> bool {
    if only_postpones(text) {
        return true;
    }
    let lower = normal(text).replace(['*', '_'], "").to_lowercase();
    let folded = fold(&lower);
    let t = folded.trim_start_matches(|c: char| !c.is_alphanumeric());
    // "erneut vertagt", "postponed again": once more is still "not now"
    let once_more = (AGAIN.iter())
        .find_map(|w| t.strip_prefix(w).filter(|r| r.starts_with(' ')))
        .map(str::trim_start)
        .or_else(|| {
            let end = t.trim_end_matches(|c: char| !c.is_alphanumeric());
            (AGAIN.iter())
                .find_map(|w| end.strip_suffix(w).filter(|r| r.ends_with([' ', ','])))
                .map(|r| r.trim_end_matches([' ', ',']))
        });
    if once_more.is_some_and(only_postpones) {
        return true;
    }
    says_not_now(t) || once_more.is_some_and(says_not_now)
}

/// [`puts_off`]'s forms with words after the word of postponement (`t`: lower case, umlauts
/// folded).
fn says_not_now(t: &str) -> bool {
    let stops = |rest: &str| rest.starts_with([',', ';', '.', '(', '!', '–', '—', '-', ':']);
    let postponed = (folded_labels().iter())
        .filter(|(section, _)| *section == Section::Items(Kind::Deferred))
        .flat_map(|(_, labels)| labels.iter())
        .filter_map(|label| t.strip_prefix(label.as_str()))
        .any(|rest| {
            let next = rest.trim_start();
            let word = next
                .split(|c: char| !c.is_alphanumeric())
                .next()
                .unwrap_or_default();
            // ("postponed again until January")
            (rest.starts_with(' ') && (UNTIL.contains(&word) || AGAIN.contains(&word)))
                || stops(next)
        });
    let later = (LATER.iter())
        .filter_map(|word| t.strip_prefix(&*fold(word)))
        .any(|rest| rest.trim_start().starts_with([',', ';', '.', '(', '!']));
    postponed || later
}

/// A label written another way than "Label: text", only for the labels of items and of the
/// result and only as written (no typo is guessed at): "[Decision] we buy one",
/// "[ToDo] Ben asks", "TODO Ben asks the landlord". Not after a dash ("Entscheidung – ob wir
/// einen Rasenmäher kaufen" is what a topic is for, "2. Beschluss – Kellerfarbe" a point of
/// an agenda, "Approved - by the landlord?" a question) and not in round brackets
/// ("(Decision) making is hard"): the owner's word of 2026-12-03.
fn loose_label(text: &str) -> Option<(Section, String)> {
    // "**Outcome** we talked" (a page's line: the result's label in bold, then the text).
    // Only this label: a word in bold that starts a sentence ("**Decisions.** Start a line
    // with …", "**Tasks** are below") says nothing about the sentence.
    for mark in ["**", "__"] {
        let found = text.trim_start().strip_prefix(mark).and_then(|inner| {
            let end = inner.find(mark)?;
            let label = inner[..end].trim();
            let plain = label.chars().all(|c| c.is_alphanumeric() || c == ' ');
            let rest = inner[end + mark.len()..].trim();
            (plain
                && !rest.is_empty()
                && exact_section(&label_words(label)) == Some(Section::Outcome))
            .then(|| (Section::Outcome, rest.to_owned()))
        });
        if found.is_some() {
            return found;
        }
    }
    let t = text.trim_start_matches(['*', '_', ' ', '\\']);
    let named = |label: &str| {
        let words = label_words(label);
        exact_section(&words)
            .filter(|s| matches!(s, Section::Items(_) | Section::Outcome))
            .filter(|_| !only_above_a_list(&words))
    };
    let rest_of = |rest: &str| -> Option<String> {
        let rest = rest.trim_start_matches(['*', '_', ' ', ':', '\\']);
        let rest = rest.trim_end_matches(['*', '_']).trim();
        (!rest.is_empty()).then(|| rest.to_owned())
    };
    // "[Decision] we buy one", "[ToDo] Ben asks"
    if let Some(inner) = t.strip_prefix('[') {
        let end = inner.char_indices().take(45).find(|(_, c)| *c == ']')?.0;
        let section = named(inner[..end].trim_end_matches('\\'))?;
        return rest_of(&inner[end + 1..]).map(|rest| (section, rest));
    }
    // "TODO Ben asks the landlord" (not "TODO list is on the fridge": "todo list" is a
    // label of its own, which is read with a colon only)
    let (first, rest) = t.split_once(' ')?;
    let todo = ["todo", "to-do"].contains(&first.to_lowercase().as_str());
    let second = rest.split_whitespace().next().unwrap_or_default();
    let longer = exact_section(&label_words(&format!("{first} {second}"))).is_some();
    (todo && !longer && rest.split_whitespace().count() >= 2)
        .then(|| rest_of(rest))
        .flatten()
        .map(|rest| (Section::Items(Kind::Task), rest))
}

/// The topic a line postpones by a word after it: "Werkzeugregal: vertagt",
/// "Tool shelf – postponed", "Werkzeugregal (verschoben)". Only by a label of postponement,
/// not by one of [`LATER`] ("Kosten: noch offen" says the costs are not known yet).
fn postponed_after(text: &str) -> Option<String> {
    let t = text.trim().trim_end_matches(['.', '!']);
    let split = |sep: &str| -> Option<(String, String)> {
        let i = t.rfind(sep)?;
        Some((t[..i].to_owned(), t[i + sep.len()..].to_owned()))
    };
    let (head, tail) = (t.strip_suffix(')').and_then(|inner| {
        let i = inner.rfind(" (")?;
        Some((inner[..i].to_owned(), inner[i + 2..].to_owned()))
    }))
    .or_else(|| {
        [": ", " – ", " — ", " - "]
            .iter()
            .find_map(|sep| split(sep))
    })?;
    let head = head.trim();
    let said = label_words(&normal(&tail).replace(['*', '_'], ""));
    (!head.is_empty() && head.chars().count() <= SHORT && says_postponed(&said))
        .then(|| head.to_owned())
}

/// `(section, rest)` of "Label: rest" (the label in the first 40 characters, maybe in bold or
/// with a parenthesis), or of "Label:" alone (rest empty).
fn inline_label(text: &str) -> Option<(Section, String)> {
    let colon = text.char_indices().take(45).find(|(_, c)| *c == ':')?.0;
    let head = &text[..colon];
    let words = label_words(head);
    let section = section_of(&words)?;
    let rest = text[colon + 1..].trim_start_matches(['*', '_', ' ']);
    let rest = rest.trim_end_matches(['*', '_']).trim().to_owned();
    (rest.is_empty() || !only_above_a_list(&words)).then_some((section, rest))
}

/// The labels of who was at the meeting, who led it and who wrote its minutes (of
/// [`Section::Admin`]'s, and only as written: no typo is guessed at for a line that is left
/// out). What stands under them goes onto no page ([`people_lines`]). Not among them: day,
/// time and place, a bare "Protokoll:", which more often opens the minutes than names their
/// writer, and "Es fehlen:", which as often lists what is missing ("Es fehlen: zwei Leitern").
const PEOPLE: &[&str] = &[
    "present",
    "attendees",
    "attendance",
    "participants",
    "absent",
    "excused",
    "not present",
    "facilitation",
    "facilitator",
    "moderation",
    "moderator",
    "minutes by",
    "minutes taken by",
    "minute taker",
    "protocol by",
    "protocol author",
    "anwesend",
    "anwesende",
    "anwesend waren",
    "anwesenheit",
    "teilnehmende",
    "teilnehmer",
    "abwesend",
    "abwesende",
    "nicht anwesend",
    "entschuldigt",
    "protokollant",
    "protokollantin",
    "protokoll von",
    "redeleitung",
    "attending",
    "in attendance",
    "apologies",
    "facilitated by",
    "chaired by",
    "notes by",
    "notes taken by",
    "note taker",
    "minutes written by",
    "anwesend sind",
    "moderiert von",
    "protokollführung",
    "protokollfuehrung",
    "protokollführer",
    "protokollführerin",
    "schriftführer",
    "schriftführerin",
    "gesprächsleitung",
    "sitzungsleitung",
    "protokoll schreibt",
    "protokoll geschrieben von",
];

/// Whether a label's words are one of [`PEOPLE`], or several joined ("Moderation &
/// Protokoll", "Moderation/Protokoll", "Facilitation and minutes") of which one is: a bare
/// "Protokoll" or "Minutes" beside such a label names who wrote them.
fn names_people(words: &str) -> bool {
    if listed(PEOPLE, words) {
        return true;
    }
    let joined = words.replace(" und ", "/").replace(" and ", "/");
    let parts: Vec<&str> = joined.split(['/', '&', '+', ',']).map(str::trim).collect();
    parts.len() > 1
        && parts.iter().any(|p| listed(PEOPLE, p))
        && (parts.iter())
            .all(|p| listed(PEOPLE, p) || ["protokoll", "minutes", "protocol"].contains(p))
}

/// Whether a text reads as names and nothing else: "Anna, Ben und Cara", "anna, ben",
/// "alle außer Ben", "all but Dan", "Eve (ab 20 Uhr Anna)", "Anna Ben Cara". Not a sentence or a note
/// ("wechselt ab Januar monatlich", "Rotation ab Januar", "noch offen"): a line taken for
/// names is left off the page, so what is not surely names stays on it.
fn names_like(text: &str) -> bool {
    // (what stands in brackets is a remark to a name)
    let mut plain = String::from(" ");
    let mut depth = 0usize;
    for c in text.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => plain.push(c),
            _ => {}
        }
    }
    let plain = plain
        .replace(" und ", ",")
        .replace(" and ", ",")
        .replace(" bis auf ", ",")
        .replace(" all but ", ",")
        .replace(" but ", ",");
    let parts: Vec<Vec<&str>> = plain
        .split([',', ';', '/', '&', '+', '|', '·', '•'])
        .map(|part| {
            part.split_whitespace()
                // (a mention is a name: "@dan:example.org")
                .filter(|w| !w.starts_with('@'))
                .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
                .filter(|w| !w.is_empty() && !listed(WITH_NAMES, &w.to_lowercase()))
                .collect()
        })
        .collect();
    let capital = |w: &&str| w.chars().next().is_some_and(char::is_uppercase);
    let several = parts.iter().filter(|p| !p.is_empty()).count() > 1;
    parts.iter().all(|words| {
        if words.iter().all(capital) {
            words.len() <= 8
        } else {
            // without capitals only as one of several: "anna, ben, cara"
            several && words.len() <= 2 && words.iter().all(|w| w.chars().all(char::is_alphabetic))
        }
    })
}

/// Whether a line is a Markdown heading.
fn is_heading(line: &str) -> bool {
    let t = line.trim();
    let hashes = t.chars().take_while(|c| *c == '#').count();
    (1..=6).contains(&hashes) && t[hashes..].starts_with(' ')
}

/// A line under one of the [`PEOPLE`] labels: "Present: Anna, Ben" (false: it says it all),
/// or the label alone as "Present:", a heading or a line in bold (true: what it names
/// follows). A sentence ("Present were Anna and Ben.") is neither, nor a label with
/// something else than names after it ("Moderation: wechselt ab Januar": [`names_like`]).
fn people_label(line: &str) -> Option<bool> {
    let t = line.trim();
    let heading = is_heading(t);
    let t = t.trim_start_matches('#').trim();
    let (_, t) = crate::protocol::strip_list_marker(t);
    let t = t.trim();
    if let Some((colon, _)) = t.char_indices().take(45).find(|(_, c)| *c == ':') {
        let said = t[colon + 1..].trim_matches(['*', '_', ' ']);
        // ("Moderation: wechselt ab Januar monatlich" is about the moderation, and stays)
        let named = names_people(&label_words(&t[..colon])) && names_like(said);
        return named.then_some(said.is_empty());
    }
    let bold = ["**", "__"]
        .iter()
        .any(|m| t.len() > 4 && t.starts_with(m) && t.ends_with(m));
    ((heading || bold) && names_people(&label_words(t))).then_some(true)
}

/// Which lines of minutes say who was at the meeting, who led it and who wrote the minutes:
/// they are carried onto no page (the owner's decision: a page has no attendance and no
/// author). `code`: the lines of code blocks, which are never among them.
///
/// A line "Present: Anna, Ben" is one. Under a label that stands alone, the lines it names
/// are: the list items right below it (after an empty line too; for a label that is a list
/// item itself, only items indented deeper), or else one line of plain text right below it
/// (below a heading, after an empty line too). Cautious on purpose, as what is taken here
/// is not on the page: a line with a colon, a heading, a line in bold, a marked line, a
/// checkbox and a line that does not read as names ([`names_like`]: a topic may be named
/// "Moderation" or "Anwesenheit") are never taken for names, and nothing is after the first
/// line that is not. A label alone under which nothing reads as names stays as well.
pub(crate) fn people_lines(lines: &[&str], code: &[bool]) -> Vec<bool> {
    struct Open {
        taken: usize,
        heading: bool,
        gap: bool,
        /// The label's indentation when it is a list item.
        item: Option<usize>,
        /// The label's line.
        label: usize,
    }
    let indent = |l: &str| l.len() - l.trim_start().len();
    let is_item = |t: &str| crate::protocol::strip_list_marker(t).1.len() != t.len();
    let mut open: Option<Open> = None;
    let mut out = vec![false; lines.len()];
    for (i, line) in lines.iter().enumerate() {
        let t = line.trim();
        if code.get(i).copied().unwrap_or(false) {
            open = None;
            continue;
        }
        if t.is_empty() {
            match &mut open {
                Some(o) if o.taken == 0 => o.gap = true,
                _ => open = None,
            }
            continue;
        }
        if let Some(alone) = people_label(t) {
            out[i] = true;
            open = alone.then(|| Open {
                taken: 0,
                heading: is_heading(t),
                gap: false,
                item: is_item(t).then(|| indent(line)),
                label: i,
            });
            continue;
        }
        let Some(o) = &mut open else { continue };
        let (checkbox, rest) = crate::protocol::strip_list_marker(t);
        let item = rest.len() != t.len();
        let bold = ["**", "__"].iter().any(|m| rest.starts_with(m));
        let names = !is_heading(t)
            && checkbox.is_none()
            && !bold
            && !rest.contains(':')
            && marker(rest).is_none()
            && rest.chars().count() <= 120
            && names_like(rest);
        let below = match o.item {
            Some(n) => item && indent(line) > n,
            None => item || (o.taken == 0 && (!o.gap || o.heading)),
        };
        if names && below {
            out[i] = true;
            o.taken += 1;
            if !item {
                open = None;
            }
        } else {
            // text right under the label that is no names: the label heads that text (a
            // topic "Moderation"), and stays with it
            if below && o.taken == 0 && !is_heading(t) {
                out[o.label] = false;
            }
            open = None;
        }
    }
    out
}

/// An entry's text, or none for what is no entry (empty, a lone dash, an ellipsis, "keine").
fn entry(text: &str) -> Option<String> {
    let t = text.trim().trim_matches(['*', '_']).trim();
    let blank = t
        .chars()
        .all(|c| matches!(c, '-' | '–' | '—' | '.' | '…' | '_' | ' ' | ':'));
    if blank {
        return None;
    }
    let lower = t.to_lowercase();
    let word = lower.trim_matches(|c: char| !c.is_alphanumeric() && c != '/');
    if listed(&NO_ENTRY, word) {
        return None;
    }
    // "none yet, we wait for the landlord", "keine, nur besprochen", "nichts (zu teuer)";
    // not a sentence that begins so: "Niemand, der nicht hier wohnt, bekommt einen
    // Schlüssel", "Nothing (except bikes) in the hallway"
    let head = lower
        .split([',', ';', '(', '–', '—'])
        .next()
        .unwrap_or_default();
    if head.len() < lower.len() && listed(NOTHING, head.trim()) {
        let after = &lower[head.len()..];
        let rest = after.trim_start_matches([',', ';', '(', '–', '—', ' ']);
        let goes_on = if after.starts_with('(') {
            !rest.trim_end_matches(['.', '!', ' ']).ends_with(')')
        } else {
            let next = rest
                .split(|c: char| !c.is_alphanumeric())
                .next()
                .unwrap_or_default();
            listed(GOES_ON, next)
        };
        if !goes_on {
            return None;
        }
    }
    Some(t.chars().take(ENTRY_MAX).collect())
}

/// Words of a day or a time that are no topic: weekdays, months (German, English) and the
/// words around them ("nächsten Sonntag", "next Sunday").
const WHEN_WORDS: &[&str] = &[
    "montag",
    "dienstag",
    "mittwoch",
    "donnerstag",
    "freitag",
    "samstag",
    "sonnabend",
    "sonntag",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
    "januar",
    "jänner",
    "january",
    "februar",
    "february",
    "märz",
    "maerz",
    "march",
    "april",
    "mai",
    "may",
    "juni",
    "june",
    "juli",
    "july",
    "august",
    "sept",
    "september",
    "oktober",
    "october",
    "november",
    "dezember",
    "december",
    "jan",
    "feb",
    "mär",
    "apr",
    "jun",
    "jul",
    "aug",
    "sep",
    "okt",
    "oct",
    "nov",
    "dez",
    "dec",
    "mon",
    "tue",
    "wed",
    "thu",
    "fri",
    "sat",
    "sun",
    "nächsten",
    "nächste",
    "nächster",
    "naechsten",
    "kommenden",
    "kommende",
    "next",
    "abends",
    "morgens",
    "clock",
];

/// The words of a text and, for each, whether it is a day or a time ("22.11.", "19:00",
/// "13/12", "19 Uhr", "7 pm", "Sonntag", "Dezember").
fn when_words(text: &str) -> Vec<(&str, bool)> {
    let words: Vec<&str> = (text.split_whitespace())
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .collect();
    (words.iter().enumerate())
        .map(|(i, w)| {
            let digits = w.chars().any(|c| c.is_ascii_digit());
            let day_or_time = digits
                && w.contains(['.', ':', '-', '/'])
                && (w.chars()).all(|c| c.is_ascii_digit() || matches!(c, '.' | ':' | '-' | '/'));
            let hour = digits
                && w.chars().all(|c| c.is_ascii_digit())
                && words.get(i + 1).is_some_and(|n| {
                    ["uhr", "pm", "am", "h"]
                        .iter()
                        .any(|u| n.eq_ignore_ascii_case(u))
                });
            let name = WHEN_WORDS.contains(&w.to_lowercase().as_str());
            (*w, day_or_time || hour || name)
        })
        .collect()
}

/// Whether an entry is only a day or a time ("auf den 22.11.", "19 Uhr", "Sonntag, 13.12."):
/// the next meeting's date, no topic. One with another word of four letters or more is a
/// topic ("Heizungsablesung am 15.1.").
pub fn only_a_date(text: &str) -> bool {
    let words = when_words(text);
    let other_long = words.iter().any(|(w, when)| {
        !when && (w.split(|c: char| !c.is_alphabetic())).any(|p| p.chars().count() >= 4)
    });
    !other_long && words.iter().any(|(_, when)| *when)
}

/// Whether a text names a day or a time at all: "Next plenum: Sunday, 19:00 at Anna's" says
/// when and where, no topic.
fn names_a_date(text: &str) -> bool {
    when_words(text).iter().any(|(_, when)| *when)
}

/// Whether a line is the minutes' title ("Protokoll Hausplenum 22.11.", "# Minutes"): a
/// minutes word at its start.
pub fn is_title(text: &str) -> bool {
    let lower = text
        .trim_start_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase();
    lower.chars().count() <= SHORT
        && TITLE_WORDS.iter().any(|w| {
            lower
                .strip_prefix(w)
                .is_some_and(|r| !r.starts_with(char::is_alphabetic))
        })
}

/// The title of a topic written with its number on a plain line: "TOP 1: Heizung", "Punkt 2
/// – Garten", "Item 3) Bins", "Thema 4. Keller", "TOP 5 Flur" (without a sign after the
/// number only for "TOP" in capitals: "Item 3 is done" is a sentence).
fn numbered_topic(text: &str) -> Option<String> {
    const WORDS: [&str; 7] = [
        "top",
        "tagesordnungspunkt",
        "punkt",
        "thema",
        "topic",
        "item",
        "point",
    ];
    let text = text.trim();
    // ("Agenda item 3: Bins")
    let text = match text.get(..7) {
        Some(agenda) if agenda.eq_ignore_ascii_case("agenda ") => &text[7..],
        _ => text,
    };
    let (first, rest) = text.split_once(' ')?;
    if !WORDS.contains(&first.to_lowercase().as_str()) {
        return None;
    }
    let rest = rest.trim_start();
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 || digits > 2 {
        return None;
    }
    let after = &rest[digits..];
    let signed = after
        .trim_start()
        .starts_with([':', '.', ')', '–', '—', '-']);
    if !(signed || (first == "TOP" && after.starts_with(' '))) {
        return None;
    }
    let title = after
        .trim_start_matches([':', '.', ')', '–', '—', '-', ' '])
        .trim_end_matches(|c: char| !c.is_alphanumeric() && !matches!(c, ')' | '?' | '!' | '"'))
        .trim();
    (title.chars().any(char::is_alphabetic)).then(|| title.to_owned())
}

/// A topic's title: without a leading emoji, number or trailing colon.
fn topic_title(text: &str) -> String {
    let t = text.trim();
    let t = t.trim_start_matches(|c: char| !c.is_alphanumeric());
    // "1. Dishwasher", "TOP 3: Projector", "3) Projector"
    let t = match t.split_once([' ', ')']) {
        Some((head, rest))
            if head
                .trim_end_matches(['.', ':', ')'])
                .chars()
                .all(|c| c.is_ascii_digit())
                && !head.is_empty() =>
        {
            rest.trim_start()
        }
        _ => t,
    };
    // "TOP 3: Projector" (compared without lower-casing the rest: "ẞ" is shorter in lower case)
    let t = match t.get(..4) {
        Some(top) if top.eq_ignore_ascii_case("top ") => t[4..]
            .trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, ':' | '.' | ' ' | '-')),
        _ => t,
    };
    t.trim_end_matches(|c: char| !c.is_alphanumeric() && !matches!(c, ')' | '?' | '!' | '"' | '\''))
        .trim()
        .to_owned()
}

/// One line of the document.
#[derive(Clone, Debug, Default)]
struct Unit {
    /// The text, emphasis markers gone, links as their text.
    text: String,
    heading: Option<u8>,
    /// Inside how many lists (0: none).
    depth: usize,
    /// The first line of a list item.
    item_start: bool,
    /// Which list item it belongs to (0: none), and the item's parent.
    item: usize,
    checkbox: Option<bool>,
    /// All of its letters were in bold.
    bold: bool,
    /// An empty line (chat) or an empty paragraph (wiki) before it.
    gap: bool,
    /// A list item with lines or points below it.
    children: bool,
    /// In the wiki: after a Shift-Enter inside its paragraph (a continuation of the line
    /// before, unless it starts an item of its own).
    soft: bool,
}

/// Builds the lines while the parser walks the document.
struct Lines<'a> {
    source: Source,
    source_lines: Vec<&'a str>,
    line_starts: Vec<usize>,
    out: Vec<Unit>,
    cur: Unit,
    bold_chars: usize,
    plain_chars: usize,
    cur_line: Option<usize>,
    last_line: Option<usize>,
    strong: usize,
    depth: usize,
    items: Vec<usize>,
    next_item: usize,
    item_fresh: bool,
    heading: Option<u8>,
    pending_gap: bool,
    soft_next: bool,
}

impl Lines<'_> {
    fn line_of(&self, offset: usize) -> usize {
        self.line_starts
            .partition_point(|&s| s <= offset)
            .saturating_sub(1)
    }

    fn gap_between(&self, from: usize, to: usize) -> bool {
        (from + 1..to).any(|i| {
            let l = self.source_lines.get(i).map_or("", |l| l.trim());
            match self.source {
                Source::Chat => l.is_empty(),
                Source::Wiki => l == "\\",
            }
        })
    }

    fn piece(&mut self, s: &str, offset: usize) {
        if self.cur_line.is_none() {
            self.cur_line = Some(self.line_of(offset));
        }
        if self.cur.text.is_empty() {
            self.cur.depth = self.depth;
            self.cur.item = self.items.last().copied().unwrap_or(0);
            self.cur.item_start = self.item_fresh;
            self.cur.heading = self.heading;
            self.cur.soft = self.soft_next;
            self.soft_next = false;
            self.item_fresh = false;
        }
        self.cur.text.push_str(s);
        let n = s.chars().filter(|c| c.is_alphanumeric()).count();
        if self.strong > 0 {
            self.bold_chars += n;
        } else {
            self.plain_chars += n;
        }
    }

    fn flush(&mut self) {
        let text = normal(&self.cur.text);
        let line = self.cur_line.take();
        let mut u = std::mem::take(&mut self.cur);
        let (bold, plain) = (self.bold_chars, self.plain_chars);
        self.bold_chars = 0;
        self.plain_chars = 0;
        if text.is_empty() || text == "\\" {
            if text == "\\" {
                self.pending_gap = true;
            }
            return;
        }
        u.text = text;
        u.bold = bold > 0 && plain == 0;
        u.gap = self.pending_gap
            || match (self.last_line, line) {
                (Some(last), Some(l)) => self.gap_between(last, l),
                _ => false,
            };
        if line.is_some() {
            self.last_line = line;
        }
        self.pending_gap = false;
        self.out.push(u);
    }
}

/// Chat text with the list marks phones and people type that Markdown does not know ("•",
/// "–", "—" and a "-" right before a letter) as "- ", outside code blocks.
fn typed_lists(text: &str) -> String {
    let mut out = Vec::new();
    let mut code = false;
    for line in text.lines() {
        let t = line.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            code = !code;
        }
        if code {
            out.push(line.to_owned());
            continue;
        }
        let indent = &line[..line.len() - t.len()];
        let mut fixed = None;
        for mark in ['•', '–', '—', '-'] {
            if let Some(rest) = t.strip_prefix(mark) {
                let starts_text = rest.starts_with(|c: char| c.is_alphabetic())
                    || (mark != '-' && rest.starts_with(' '));
                if starts_text {
                    fixed = Some(format!("{indent}- {}", rest.trim_start()));
                }
                break;
            }
        }
        out.push(fixed.unwrap_or_else(|| line.to_owned()));
    }
    out.join("\n")
}

/// The document as lines.
fn units(text: &str, source: Source) -> Vec<Unit> {
    let text = match source {
        // Shift-Enter in Outline is a literal "\n" inside a paragraph
        Source::Wiki => text.replace("\\n", "\n"),
        Source::Chat => typed_lists(text),
    };
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TABLES);
    let mut b = Lines {
        source,
        source_lines: text.lines().collect(),
        line_starts: std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect(),
        out: Vec::new(),
        cur: Unit::default(),
        bold_chars: 0,
        plain_chars: 0,
        cur_line: None,
        last_line: None,
        strong: 0,
        depth: 0,
        items: Vec::new(),
        next_item: 0,
        item_fresh: false,
        heading: None,
        pending_gap: false,
        soft_next: false,
    };
    let mut code_block = false;
    let mut table = false;
    for (event, range) in Parser::new_ext(&text, options).into_offset_iter() {
        if code_block {
            if matches!(event, Event::End(TagEnd::CodeBlock)) {
                code_block = false;
            }
            continue;
        }
        if table {
            if matches!(event, Event::End(TagEnd::Table)) {
                table = false;
            }
            continue;
        }
        match event {
            Event::Start(Tag::CodeBlock(_)) => {
                b.flush();
                code_block = true;
            }
            Event::Start(Tag::Table(_)) => {
                b.flush();
                table = true;
            }
            Event::Start(Tag::Heading { level, .. }) => {
                b.flush();
                b.soft_next = false;
                b.heading = Some(match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                });
            }
            Event::End(TagEnd::Heading(_)) => {
                b.flush();
                b.heading = None;
            }
            Event::Start(Tag::Paragraph) | Event::End(TagEnd::Paragraph) | Event::Rule => {
                b.flush();
                b.soft_next = false;
            }
            Event::Start(Tag::List(_)) => {
                b.flush();
                b.soft_next = false;
                b.depth += 1;
            }
            Event::End(TagEnd::List(_)) => {
                b.flush();
                b.depth = b.depth.saturating_sub(1);
            }
            Event::Start(Tag::Item) => {
                b.flush();
                b.soft_next = false;
                b.next_item += 1;
                let id = b.next_item;
                b.items.push(id);
                b.item_fresh = true;
            }
            Event::End(TagEnd::Item) => {
                b.flush();
                b.items.pop();
                b.item_fresh = false;
            }
            Event::TaskListMarker(done) => {
                b.piece("", range.start);
                b.cur.checkbox = Some(done);
            }
            Event::SoftBreak | Event::HardBreak => {
                b.flush();
                b.soft_next = source == Source::Wiki;
            }
            Event::Start(Tag::Strong) => b.strong += 1,
            Event::End(TagEnd::Strong) => b.strong = b.strong.saturating_sub(1),
            Event::Text(s) => {
                // a line break inside a text (Outline's Shift-Enter, after the replace above)
                for (n, piece) in s.split('\n').enumerate() {
                    if n > 0 {
                        b.flush();
                    }
                    b.piece(piece, range.start);
                }
            }
            Event::Code(s) => b.piece(&s, range.start),
            _ => {}
        }
    }
    b.flush();
    // in the wiki a Shift-Enter line that starts nothing of its own continues the line before
    let mut out: Vec<Unit> = Vec::new();
    for u in b.out {
        let continues = u.soft
            && u.checkbox.is_none()
            && marker(&u.text).is_none()
            && inline_label(&u.text).is_none();
        match out.last_mut() {
            Some(prev) if continues => {
                prev.text.push(' ');
                prev.text.push_str(&u.text);
            }
            _ => out.push(u),
        }
    }
    // a list item with something below it (a nested point or a further line)
    for i in 0..out.len() {
        if out[i].item_start {
            let (item, depth) = (out[i].item, out[i].depth);
            out[i].children = out
                .get(i + 1)
                .is_some_and(|n| n.depth > depth || (n.item == item && !n.item_start));
        }
    }
    out
}

/// An open section.
struct Open {
    section: Section,
    /// The list depth of its label (a list item label: its points are deeper).
    depth: usize,
    /// Whether its first entry was a list item; None: no entry yet.
    list: Option<bool>,
    /// Opened by a heading ("## Tasks"): what follows it after an empty line is its.
    heading: bool,
}

/// What `text` says.
pub fn parse(text: &str, source: Source) -> Record {
    let us = units(text, source);
    let mut rec = Record::default();
    // (level, title): headings 1-6, a bold line 7, a line ending with a colon 8, a list topic
    // 10 + its depth
    let mut topics: Vec<(usize, String)> = Vec::new();
    let mut open: Option<Open> = None;
    // below a label of what a topic is about ("**Background**"), up to the result's label,
    // the next topic or a heading: a label there opens no list ("Decisions so far" and a
    // list are a part of the background)
    let mut about = false;

    let push_topic =
        |topics: &mut Vec<(usize, String)>, rec: &mut Record, level: usize, title: String| {
            while topics.last().is_some_and(|(l, _)| *l >= level) {
                topics.pop();
            }
            if !rec.topics.contains(&title) {
                rec.topics.push(title.clone());
            }
            topics.push((level, title));
        };
    let emit =
        |rec: &mut Record, topics: &[(usize, String)], kind: Kind, text: &str, marked: bool| {
            let Some(text) = entry(text) else {
                return;
            };
            // a postponement that names only a day: under a topic it marked ("Vertagt: auf
            // Januar", "⏳ 22.11."), that topic until then; else (a point of the template's
            // "Postponed:" after all topics) nothing
            let dated = kind == Kind::Deferred && only_a_date(&text);
            if dated && !(marked && !topics.is_empty()) {
                return;
            }
            // "Beschluss: vertagt", "Decision: postponed until spring", "⏳ next time": nothing
            // is decided, and what is put off is the topic it stands under (without one there
            // is nothing to put off)
            let later = dated
                || matches!(
                    kind,
                    Kind::Approved | Kind::Compromise | Kind::Rejected | Kind::Deferred
                ) && puts_off(&text);
            let (kind, text) = match (later, topics.last()) {
                (true, Some((_, topic))) => (Kind::Deferred, topic.clone()),
                (true, None) => return,
                (false, _) => (kind, text),
            };
            let item = Item {
                kind,
                topic: topics.last().map(|(_, t)| t.clone()),
                text,
                marked,
            };
            if !rec
                .items
                .iter()
                .any(|i| i.kind == item.kind && i.topic == item.topic && i.text == item.text)
            {
                rec.items.push(item);
            }
        };
    let section_entry = |rec: &mut Record,
                         topics: &[(usize, String)],
                         section: Section,
                         text: &str,
                         marked: bool|
     -> bool {
        match section {
            Section::Items(kind) => {
                emit(rec, topics, kind, text, marked);
                true
            }
            // "Outcome: vertagt", "Ergebnis" and below it "später" or "vertagt auf Januar": the
            // topic is put off, as a page's topic whose result says so (`page::read`)
            Section::Outcome => {
                match topics.last().filter(|_| puts_off(text)) {
                    Some((_, topic)) => emit(rec, topics, Kind::Deferred, &topic.clone(), true),
                    None => emit(rec, topics, Kind::Result, text, marked),
                }
                true
            }
            Section::Agenda => {
                if let Some(t) = entry(text) {
                    let t = topic_title(&t);
                    if !t.is_empty() && !rec.agenda.contains(&t) {
                        rec.agenda.push(t);
                    }
                }
                true
            }
            // "Next plenum: Sunday, 19:00 at Anna's" on one line says when, not what; a
            // point under the label is a topic unless it is only a day
            Section::Next => {
                let when = |t: &str| {
                    if marked {
                        names_a_date(t)
                    } else {
                        only_a_date(t)
                    }
                };
                if let Some(t) = entry(text).filter(|t| !when(t)) {
                    if !rec.next.contains(&t) {
                        rec.next.push(t);
                    }
                }
                true
            }
            Section::Notes | Section::Admin => false,
        }
    };

    for (i, u) in us.iter().enumerate() {
        let t = u.text.trim();
        let list = u.depth > 0;
        // a section ends: at a gap once it has entries, or before it has any unless a list
        // or a heading's text follows ("Tasks:" left empty, then the minutes go on); a list
        // label's at its level again
        if let Some(o) = &open {
            // (the result's label too: the template has "**Outcome**" on a line of its own,
            // and what people write below it after an empty line is the result; what it
            // makes of an unmarked line is a result, never a decision or a task)
            let waits = u.item_start || o.heading || o.section == Section::Outcome;
            let gap_ends = u.gap && (o.list.is_some() || !waits);
            let out_of_label = o.depth > 0 && u.depth <= o.depth && u.item_start;
            if gap_ends || out_of_label {
                open = None;
            }
        }
        // the minutes' title
        if (i == 0 || u.heading == Some(1)) && is_title(t) && marker(t).is_none() {
            continue;
        }
        let short = t.chars().count() <= SHORT;
        // a section's name alone on a line of its own ("Outcome", "Beschlüsse"), as written
        let bare = short
            && u.depth == 0
            && u.heading.is_none()
            && !u.bold
            && u.checkbox.is_none()
            && !t.contains(':')
            && alone_section(&label_words(t)).is_some();
        // a heading, a line in bold: a label or a topic
        if u.heading.is_some()
            || bare
            || (u.bold && short && marker(t).is_none() && u.checkbox.is_none())
        {
            let words = label_words(t);
            // a numbered heading is a topic whatever its title: the chat template numbers the
            // page's topics ("## 2. Aufgaben"), which may be named like a label
            let numbered = (t.split_once([' ', ')']))
                .map(|(head, _)| head.trim_end_matches(['.', ')']))
                .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
            if let Some(section) = section_of(&words).filter(|_| !numbered) {
                // a heading label ("## Tasks") ends the topics at its level and below
                if let Some(h) = u.heading {
                    while topics.last().is_some_and(|(l, _)| *l >= usize::from(h)) {
                        topics.pop();
                    }
                }
                let in_about = about && u.heading.is_none();
                about = match section {
                    _ if listed(ABOUT, &words) => true,
                    Section::Items(_) => in_about,
                    _ => false,
                };
                if in_about && matches!(section, Section::Items(_)) {
                    open = None;
                    continue;
                }
                open = Some(Open {
                    section,
                    depth: if u.item_start { u.depth } else { 0 },
                    list: None,
                    heading: u.heading.is_some(),
                });
                continue;
            }
            // ("## Report: the finance group" is a topic, not a note that is read for nothing)
            // (and a numbered one is a topic whatever its title: "## 1. Beschluss: Keller", a
            // topic of the page the chat template wrote so)
            let labelled = inline_label(t).filter(|(s, r)| {
                !r.is_empty() && !numbered && !(u.heading.is_some() && *s == Section::Notes)
            });
            if let Some((section, rest)) = labelled {
                match said_in_outcome(&rest).filter(|_| section == Section::Outcome) {
                    Some((kind, text)) => emit(&mut rec, &topics, kind, &text, true),
                    None => {
                        section_entry(&mut rec, &topics, section, &rest, true);
                    }
                }
                rec.substance += usize::from(section != Section::Admin);
                // (the result on its label's line ends what the topic is about, as on a page)
                about &= section != Section::Outcome;
                open = None;
                continue;
            }
            let level = match u.heading {
                Some(h) => usize::from(h),
                None if list => 10 + u.depth,
                None => 7,
            };
            let title = topic_title(t);
            if !title.is_empty() {
                push_topic(&mut topics, &mut rec, level, title);
            }
            open = None;
            about = false;
            continue;
        }
        // a line with a marker
        if let Some((kind, rest)) = marker(t) {
            // "✅ Approved: …": the label says it again; "❌ Abgelehnt: …" too
            let (kind, rest) = match inline_label(rest).or_else(|| loose_label(rest)) {
                Some((Section::Items(k), r)) => (k, r),
                Some((Section::Outcome, r)) => (kind, r),
                _ => (kind, rest.to_owned()),
            };
            if entry(&rest).is_some() {
                rec.substance += 1;
            }
            emit(&mut rec, &topics, kind, &rest, true);
            if let Some(o) = &mut open {
                o.list.get_or_insert(u.item_start);
            }
            continue;
        }
        if let Some(done) = u.checkbox {
            let in_done = open
                .as_ref()
                .is_some_and(|o| o.section == Section::Items(Kind::Done));
            match (done, in_done) {
                (true, _) => emit(&mut rec, &topics, Kind::Done, t, true),
                // the template's open tasks under "Done:" that nobody ticked: not read, and
                // nothing written into the template either
                (false, true) => continue,
                (false, false) => emit(&mut rec, &topics, Kind::Task, t, true),
            }
            if entry(t).is_some() {
                rec.substance += 1;
            }
            continue;
        }
        // "Label: text" or "Label:" alone; a label written another way ("[Decision] …",
        // "TODO …"), not in an agenda's list, whose points are titles
        let listing =
            (open.as_ref()).is_some_and(|o| matches!(o.section, Section::Agenda | Section::Next));
        // "TOP 1: Heizung", "Punkt 2 – Garten", "Item 3: Bins": a topic
        if let Some(title) = numbered_topic(t).filter(|_| short && !listing) {
            let level = if list { 10 + u.depth } else { 8 };
            push_topic(&mut topics, &mut rec, level, title);
            open = None;
            about = false;
            continue;
        }
        let labelled = inline_label(t).or_else(|| loose_label(t).filter(|_| !listing));
        if let Some((section, rest)) = labelled {
            if rest.is_empty() {
                let words = label_words(t);
                let in_about = about;
                about = match section {
                    _ if listed(ABOUT, &words) => true,
                    Section::Items(_) => in_about,
                    _ => false,
                };
                if in_about && matches!(section, Section::Items(_)) {
                    open = None;
                    continue;
                }
                open = Some(Open {
                    section,
                    depth: if u.item_start { u.depth } else { 0 },
                    list: None,
                    heading: false,
                });
            } else {
                rec.substance += usize::from(section != Section::Admin);
                // ("Ergebnis: lange geredet" ends what the topic is about, as on a page)
                about &= section != Section::Outcome;
                if section == Section::Agenda {
                    for part in rest.split([',', ';']) {
                        section_entry(&mut rec, &topics, section, part, true);
                    }
                } else if let Some((kind, text)) =
                    said_in_outcome(&rest).filter(|_| section == Section::Outcome)
                {
                    // "Outcome: ✅ we buy one", "Ergebnis: Beschluss: wir kaufen eine"
                    emit(&mut rec, &topics, kind, &text, true);
                } else {
                    section_entry(&mut rec, &topics, section, &rest, true);
                }
                open = None;
            }
            continue;
        }
        // "Projector: ✅ a screen in the basement"
        if let Some((head, rest)) = t.split_once(": ") {
            if head.chars().count() <= 40 {
                if let Some((kind, r)) = marker(rest) {
                    rec.substance += 1;
                    emit(&mut rec, &topics, kind, &format!("{head}: {r}"), true);
                    continue;
                }
            }
        }
        // "Tool shelf: postponed", "Werkzeugregal (vertagt)"
        if let Some(topic) = postponed_after(t).filter(|_| !listing) {
            rec.substance += 1;
            emit(&mut rec, &topics, Kind::Deferred, &topic, true);
            continue;
        }
        rec.substance += 1;
        let in_section = open.as_ref().map(|o| o.section);
        // a short line ending with a colon, outside a section's list: a topic ("Beamer:")
        let colon_topic = short
            && t.ends_with(':')
            && !matches!(in_section, Some(Section::Agenda | Section::Next));
        if colon_topic {
            rec.substance -= 1;
            let title = topic_title(t);
            if !title.is_empty() {
                let level = if list { 10 + u.depth } else { 8 };
                push_topic(&mut topics, &mut rec, level, title);
            }
            open = None;
            about = false;
            continue;
        }
        // a short list item with points below it, outside a section: a topic
        let list_topic = u.item_start && u.children && short && open.is_none();
        if list_topic {
            rec.substance -= 1;
            let title = topic_title(t);
            if !title.is_empty() {
                push_topic(&mut topics, &mut rec, 10 + u.depth, title);
            }
            continue;
        }
        if let Some(o) = &mut open {
            // a line that starts no point (also one Markdown joins to the point above it)
            // after a section's list ends it: the minutes go on
            if o.list == Some(true) && !u.item_start {
                open = None;
                continue;
            }
            // in the wiki every line is a paragraph: only points are a section's entries
            if source == Source::Wiki && !u.item_start && !matches!(o.section, Section::Outcome) {
                continue;
            }
            o.list.get_or_insert(u.item_start);
            let section = o.section;
            section_entry(&mut rec, &topics, section, t, false);
        }
    }
    rec
}

impl Record {
    /// The items of `kind`.
    pub fn of(&self, kind: Kind) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(move |i| i.kind == kind)
    }

    /// The agenda's points that no topic of the minutes is about.
    #[cfg(test)]
    pub fn agenda_without_notes(&self) -> Vec<String> {
        self.agenda
            .iter()
            .filter(|a| {
                !self
                    .topics
                    .iter()
                    .any(|t| crate::minutes::same(a, t) || crate::minutes::same(t, a))
            })
            .cloned()
            .collect()
    }

    /// What the plenum's lists take (decisions, tasks, postponed topics, done tasks): a
    /// decision and a postponed point with their topic ("Projector: …"), so the decision list says
    /// what it is about and a postponed point finds its topic on the page; a rejection and a
    /// compromise marked as such.
    pub fn to_read(&self) -> Read {
        let mut r = Read::default();
        let add = |list: &mut Vec<String>, text: String| {
            if !list.contains(&text) {
                list.push(text);
            }
        };
        for i in &self.items {
            let about = with_topic(i);
            match i.kind {
                Kind::Approved => add(&mut r.decisions, about),
                Kind::Compromise => add(&mut r.decisions, format!("🤝 {about}")),
                Kind::Rejected => add(&mut r.decisions, format!("❌ {about}")),
                Kind::Deferred => add(&mut r.postponed, about),
                Kind::Task => add(&mut r.tasks, i.text.clone()),
                Kind::Done => add(&mut r.done, i.text.clone()),
                Kind::Result | Kind::Question | Kind::Info => {}
            }
        }
        for n in &self.next {
            add(&mut r.postponed, n.clone());
        }
        r
    }
}

/// An item's text with its topic in front (a marked item's: [`Item::marked`]), unless the
/// text names it already.
pub fn with_topic(i: &Item) -> String {
    match &i.topic {
        Some(topic)
            if i.marked
                && !crate::minutes::same(topic, &i.text)
                && !loose_contains(&i.text, topic) =>
        {
            format!("{topic}: {}", i.text)
        }
        _ => i.text.clone(),
    }
}

fn loose_contains(text: &str, part: &str) -> bool {
    let l = |s: &str| {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let (t, p) = (l(text), l(part));
    !p.is_empty() && format!(" {t} ").contains(&format!(" {p} "))
}

#[cfg(test)]
mod tests;
