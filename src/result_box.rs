//! The result box on a meeting's page, between the bot and the people who write the page
//! (docs/PLENUM-PAGES.md §16): whose the page's box is, and what the bot does about it now.
//!
//! The page is people's, and nothing marks a box as the bot's: Outline keeps no hidden mark
//! through its editor. So the bot knows its box by what it reads as ([`crate::merge::stamp`],
//! which is the same after Outline's round trip): the page's box is the bot's while it reads
//! as the box the bot wrote. Every write is kept as an intent first and counts only once the
//! page is read again with it on ([`OwnBox::writing`]): a lost answer, a restart or a save in
//! a browser that won against the write leave nothing the bot does not know. A box that reads
//! as anything else is people's and stays as it is, for good ([`OwnBox::left`]).
//!
//! Pure: [`step`] is given the page as just read and says what to write; `engine/close.rs`
//! does it.

use chrono::{DateTime, Duration, Utc};

use crate::{
    merge::stamp,
    page,
    state::{BoxLeft, BoxWrite, OwnBox},
};

/// Writes in a row that were not on the page afterwards before the bot gives the box up.
pub const ATTEMPTS: u32 = 3;

/// The page and the minutes as they are now.
pub struct Look<'a> {
    /// The page's Markdown as just read.
    pub page: &'a str,
    /// The box the minutes give ([`crate::summary::result_box`]); None: no decision.
    pub want: Option<&'a str>,
    /// The box a version before wrote on this page ([`crate::state::Close::box_written`]).
    pub legacy: Option<u64>,
    /// That version's box may be replaced now: the page's minutes changed.
    pub replace_legacy: bool,
    /// A change is written only once the minutes have given the same for this long (people
    /// save while they are still writing); None: at once.
    pub settle: Option<Duration>,
    pub now: DateTime<Utc>,
}

/// What the bot does now.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// Nothing: the page shows what the minutes give, or a change has yet to settle, or the
    /// box is not the bot's.
    Rest,
    /// The box onto the page, which has none.
    Insert(String),
    /// Exactly `find` (the page's box as just read, on the page once) becomes `text`.
    Replace { find: String, text: String },
    /// The page's box is left alone from now on: said once, now.
    Leave(BoxLeft),
}

/// One step. `own` is changed to what is true after it: the caller saves it before it writes.
pub fn step(own: &mut OwnBox, look: &Look<'_>) -> Step {
    if own.left.is_some() {
        return Step::Rest;
    }
    let boxes = page::boxes(look.page);
    let shown = match boxes.as_slice() {
        [] => None,
        [one] => Some(&look.page[one.clone()]),
        _ => return leave(own, BoxLeft::Several),
    };
    let on_page = shown.map(stamp);

    // whose the page's box is
    let pending = own.writing.take();
    match (pending, on_page) {
        (Some(BoxWrite::Put(new)), Some(read)) if read == new => seen(own, Some(new)),
        (Some(BoxWrite::Remove), None) => seen(own, None),
        // the page is as before the write (it was lost), or as the bot left it
        (_, read) if read == own.written => {}
        (None, Some(read)) if own.written.is_none() && look.legacy == Some(read) => {
            if !look.replace_legacy {
                return Step::Rest;
            }
            own.written = Some(read);
        }
        (None, Some(_)) if own.written.is_none() => return leave(own, BoxLeft::Theirs),
        (_, Some(_)) => return leave(own, BoxLeft::Changed),
        (_, None) => return leave(own, BoxLeft::Removed),
    }

    // what the minutes give
    let want = look.want.map(stamp);
    if want == own.written {
        own.wanted = None;
        return Step::Rest;
    }
    if own.attempts >= ATTEMPTS {
        return leave(own, BoxLeft::Lost);
    }
    if let Some(quiet) = look.settle {
        match own.wanted {
            Some((wanted, since)) if wanted == want => {
                if look.now - since < quiet {
                    return Step::Rest;
                }
            }
            _ => {
                own.wanted = Some((want, look.now));
                return Step::Rest;
            }
        }
    }
    if shown.is_some_and(|find| look.page.matches(find).count() != 1) {
        // the same text twice (one outside a notice): a patch could hit the other
        return leave(own, BoxLeft::Several);
    }
    own.wanted = None;
    own.attempts += 1;
    own.writing = Some(want.map_or(BoxWrite::Remove, BoxWrite::Put));
    match (shown, look.want) {
        (None, Some(text)) => Step::Insert(text.to_owned()),
        (Some(find), text) => Step::Replace {
            find: find.to_owned(),
            // without a decision the page has its marker again: where the next box goes
            text: text.unwrap_or(page::RESULT_MARKER).to_owned(),
        },
        // (no box wanted and none there is `want == own.written` above)
        (None, None) => Step::Rest,
    }
}

/// The write is on the page.
fn seen(own: &mut OwnBox, written: Option<u64>) {
    own.written = written;
    own.attempts = 0;
}

fn leave(own: &mut OwnBox, why: BoxLeft) -> Step {
    *own = OwnBox {
        left: Some(why),
        written: own.written,
        ..Default::default()
    };
    Step::Leave(why)
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = ":::success\n**Result of the plenum**\n\n- ✅ yellow bins\n:::";
    const B: &str = ":::success\n**Result of the plenum**\n\n- ✅ green bins\n:::";
    /// The box as a version before wrote it.
    const OLD: &str = ":::success\n**Result of the plenum** (filled in by the bot when the minutes were closed)\n\n- ✅ Decided: yellow bins\n- 📌 Tasks: Ben: order them\n:::";

    fn page(top: &str) -> String {
        format!("**House plenum**\n\n{top}\n\n## Topics\n\n### Bins\n\nDecision: yellow bins\n")
    }

    fn at(minute: i64) -> DateTime<Utc> {
        "2026-11-02T09:00:00Z".parse::<DateTime<Utc>>().unwrap() + Duration::minutes(minute)
    }

    fn look<'a>(page: &'a str, want: Option<&'a str>) -> Look<'a> {
        Look {
            page,
            want,
            legacy: None,
            replace_legacy: false,
            settle: None,
            now: at(0),
        }
    }

    /// The box as Outline gives it back: its own list marks and escapes.
    fn respelled(text: &str) -> String {
        text.replace("\n- ", "\n* ").replace("\n\n*", "\n\n\n*")
    }

    #[test]
    fn a_box_is_put_on_the_page_and_counts_once_it_is_seen_there() {
        let mut own = OwnBox::default();
        let empty = page(page::RESULT_MARKER);
        assert_eq!(
            step(&mut own, &look(&empty, Some(A))),
            Step::Insert(A.into())
        );
        assert_eq!(own.writing, Some(BoxWrite::Put(stamp(A))));
        assert_eq!((own.written, own.attempts), (None, 1));
        // read again with the box on it, in Outline's spelling: the bot's
        let with = page(&respelled(A));
        assert_eq!(step(&mut own, &look(&with, Some(A))), Step::Rest);
        assert_eq!(
            own,
            OwnBox {
                written: Some(stamp(A)),
                ..Default::default()
            }
        );
        // and nothing more, however often it is looked at
        for _ in 0..3 {
            assert_eq!(step(&mut own, &look(&with, Some(A))), Step::Rest);
        }
        assert_eq!(own.attempts, 0);
    }

    #[test]
    fn no_decision_no_box() {
        let mut own = OwnBox::default();
        let empty = page(page::RESULT_MARKER);
        assert_eq!(step(&mut own, &look(&empty, None)), Step::Rest);
        assert_eq!(own, OwnBox::default());
    }

    #[test]
    fn the_box_follows_the_minutes_and_goes_when_they_decide_nothing() {
        let mut own = OwnBox {
            written: Some(stamp(A)),
            ..Default::default()
        };
        let with = page(&respelled(A));
        let shown = respelled(A);
        // another decision: exactly the box as read is replaced
        assert_eq!(
            step(&mut own, &look(&with, Some(B))),
            Step::Replace {
                find: shown.clone(),
                text: B.into()
            }
        );
        let with = page(B);
        assert_eq!(step(&mut own, &look(&with, Some(B))), Step::Rest);
        assert_eq!(own.written, Some(stamp(B)));
        // no decision any more: the marker is back in its place
        assert_eq!(
            step(&mut own, &look(&with, None)),
            Step::Replace {
                find: B.into(),
                text: page::RESULT_MARKER.into()
            }
        );
        assert_eq!(own.writing, Some(BoxWrite::Remove));
        let empty = page(page::RESULT_MARKER);
        assert_eq!(step(&mut own, &look(&empty, None)), Step::Rest);
        assert_eq!(own, OwnBox::default());
        // and a decision again later: a box again
        assert_eq!(
            step(&mut own, &look(&empty, Some(A))),
            Step::Insert(A.into())
        );
    }

    #[test]
    fn a_write_that_is_not_on_the_page_is_tried_again_and_given_up_after_three() {
        let mut own = OwnBox::default();
        let empty = page(page::RESULT_MARKER);
        for attempt in 1..=ATTEMPTS {
            assert_eq!(
                step(&mut own, &look(&empty, Some(A))),
                Step::Insert(A.into())
            );
            assert_eq!(own.attempts, attempt);
        }
        assert_eq!(
            step(&mut own, &look(&empty, Some(A))),
            Step::Leave(BoxLeft::Lost)
        );
        assert_eq!(step(&mut own, &look(&empty, Some(A))), Step::Rest);
        // the same for a change of the box that never shows
        let mut own = OwnBox {
            written: Some(stamp(A)),
            ..Default::default()
        };
        let with = page(A);
        for _ in 0..ATTEMPTS {
            assert!(matches!(
                step(&mut own, &look(&with, Some(B))),
                Step::Replace { .. }
            ));
        }
        assert_eq!(
            step(&mut own, &look(&with, Some(B))),
            Step::Leave(BoxLeft::Lost)
        );
        assert_eq!(own.written, Some(stamp(A)), "what is there is still known");
    }

    #[test]
    fn a_write_whose_answer_was_lost_is_found_on_the_page() {
        // kept as an intent, then the bot stopped: the page may have it or not
        let mut own = OwnBox {
            written: Some(stamp(A)),
            writing: Some(BoxWrite::Put(stamp(B))),
            attempts: 1,
            ..Default::default()
        };
        let through = page(B);
        assert_eq!(step(&mut own.clone(), &look(&through, Some(B))), Step::Rest);
        let not_through = page(A);
        assert!(matches!(
            step(&mut own, &look(&not_through, Some(B))),
            Step::Replace { .. }
        ));
        assert_eq!(own.attempts, 2);
    }

    #[test]
    fn a_box_people_changed_or_took_away_is_theirs_for_good() {
        let written = OwnBox {
            written: Some(stamp(A)),
            ..Default::default()
        };
        // a word changed
        let mut own = written.clone();
        let edited = page(&A.replace("yellow bins", "yellow bins, two of them"));
        assert_eq!(
            step(&mut own, &look(&edited, Some(B))),
            Step::Leave(BoxLeft::Changed)
        );
        // told once; after that nothing, whatever the minutes say and also when the box
        // reads as the bot's again
        for p in [&edited, &page(A), &page(page::RESULT_MARKER)] {
            assert_eq!(step(&mut own, &look(p, Some(B))), Step::Rest);
            assert_eq!(step(&mut own, &look(p, None)), Step::Rest);
        }
        // a line added by hand below the bot's
        let mut own = written.clone();
        let added = page(&A.replace("\n:::", "\n- and the cellar is cleared\n:::"));
        assert_eq!(
            step(&mut own, &look(&added, Some(A))),
            Step::Leave(BoxLeft::Changed)
        );
        // taken away: not put back
        let mut own = written.clone();
        let gone = page("");
        assert_eq!(
            step(&mut own, &look(&gone, Some(A))),
            Step::Leave(BoxLeft::Removed)
        );
        // changed while a write of the bot was under way: theirs too
        let mut own = OwnBox {
            writing: Some(BoxWrite::Put(stamp(B))),
            ..written.clone()
        };
        assert_eq!(
            step(&mut own, &look(&edited, Some(B))),
            Step::Leave(BoxLeft::Changed)
        );
        // taken away while the bot was removing it is the same page: no box, nothing to say
        let mut own = OwnBox {
            writing: Some(BoxWrite::Remove),
            ..written
        };
        assert_eq!(step(&mut own, &look(&gone, None)), Step::Rest);
        assert_eq!(own, OwnBox::default());
    }

    #[test]
    fn a_box_the_bot_never_wrote_is_not_touched() {
        let theirs = page(":::info\n**Result of the plenum**\n\nWe wrote this ourselves.\n:::");
        let mut own = OwnBox::default();
        assert_eq!(
            step(&mut own, &look(&theirs, Some(A))),
            Step::Leave(BoxLeft::Theirs)
        );
        assert_eq!(step(&mut own, &look(&theirs, Some(A))), Step::Rest);
        // two boxes (one copied): which is the bot's is not asked
        let mut own = OwnBox {
            written: Some(stamp(A)),
            ..Default::default()
        };
        let twice = page(&format!("{A}\n\n{A}"));
        assert_eq!(
            step(&mut own, &look(&twice, Some(B))),
            Step::Leave(BoxLeft::Several)
        );
    }

    #[test]
    fn a_change_is_written_once_it_has_settled() {
        let quiet = Duration::hours(1);
        let mut own = OwnBox {
            written: Some(stamp(A)),
            ..Default::default()
        };
        let with = page(A);
        let check = |own: &mut OwnBox, want: Option<&str>, minute: i64| {
            step(
                own,
                &Look {
                    settle: Some(quiet),
                    now: at(minute),
                    ..look(&with, want)
                },
            )
        };
        assert_eq!(check(&mut own, Some(B), 0), Step::Rest);
        assert_eq!(own.wanted, Some((Some(stamp(B)), at(0))));
        assert_eq!(check(&mut own, Some(B), 45), Step::Rest);
        // still being written: the hour starts anew
        let c = B.replace("green", "green and blue");
        assert_eq!(check(&mut own, Some(&c), 50), Step::Rest);
        assert_eq!(check(&mut own, Some(&c), 105), Step::Rest);
        assert!(matches!(
            check(&mut own, Some(&c), 110),
            Step::Replace { .. }
        ));
        assert_eq!(own.wanted, None);
        // changed and changed back: nothing was written, nothing is waited for
        let mut own = OwnBox {
            written: Some(stamp(A)),
            ..Default::default()
        };
        assert_eq!(check(&mut own, None, 0), Step::Rest);
        assert_eq!(check(&mut own, Some(A), 30), Step::Rest);
        assert_eq!(own.wanted, None);
        assert_eq!(check(&mut own, Some(A), 300), Step::Rest);
        assert_eq!(own.attempts, 0);
    }

    #[test]
    fn the_box_of_a_version_before_stays_until_the_minutes_change() {
        let legacy = Some(stamp(OLD));
        let old = page(&respelled(OLD));
        let with = |replace_legacy: bool, page: &'static str| Look {
            legacy,
            replace_legacy,
            ..look(page, Some(A))
        };
        let old: &'static str = Box::leak(old.into_boxed_str());
        // looked at: left as it is, as often as it is looked at
        let mut own = OwnBox::default();
        for _ in 0..3 {
            assert_eq!(step(&mut own, &with(false, old)), Step::Rest);
        }
        assert_eq!(own, OwnBox::default());
        // the minutes changed: the decisions' box takes its place
        assert_eq!(
            step(&mut own, &with(true, old)),
            Step::Replace {
                find: respelled(OLD),
                text: A.into()
            }
        );
        // one people changed since is theirs
        let mut own = OwnBox::default();
        let edited: &'static str =
            Box::leak(old.replace("Ben: order them", "Cara").into_boxed_str());
        assert_eq!(
            step(&mut own, &with(true, edited)),
            Step::Leave(BoxLeft::Theirs)
        );
    }

    #[test]
    fn the_text_of_the_box_elsewhere_on_the_page_stops_the_write() {
        // quoted in a code block further down: a patch replaces the first it finds
        let mut own = OwnBox {
            written: Some(stamp(A)),
            ..Default::default()
        };
        let quoted = format!("{}\n```\n{A}\n```\n", page(A));
        assert_eq!(
            step(&mut own, &look(&quoted, Some(B))),
            Step::Leave(BoxLeft::Several)
        );
    }
}
