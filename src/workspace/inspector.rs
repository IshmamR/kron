use super::parts::COMPACT;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{ActiveTheme, IconName, Sizable, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ElementId, Entity, HighlightStyle, IntoElement, SharedString, StyledText,
    UnderlineStyle, Window, div, prelude::*, px,
};
use rusqlite::{Connection, OptionalExtension};
use uuid::Uuid;

use super::ShowFact;
use super::job_view::{ShownLine, ShownResume};
use super::parts::{
    Source, arrow_keys_used, caption, card, entry_label, fact_kind_label, fact_status, heading,
    key_hint, notice, source_excerpt, sources, text_field,
};
use crate::database::{Database, Error};
use crate::model::verifier::GivenFact;
use crate::model::{
    ClaimId, EntryId, FactChange, FactId, FactKind, LineId, ResumeId, Review, ReviewReason,
    UnsupportedReason,
};
use crate::model::{commands, generation, verifier};

/// Longer merge chains than this are a loop, which merging never makes.
const MERGE_DEPTH: usize = 64;
/// Around the selected line's editor, for its keys.
pub(super) const LINE_EDITOR_CONTEXT: &str = "LineEditor";

/// The job view's right-hand panel: where the selected line came from, and
/// what the generator couldn't back with a fact.
#[derive(IntoElement)]
pub struct Inspector {
    database: Entity<Database>,
    resume: Rc<ShownResume>,
    inspection: Rc<Inspection>,
    /// Holds the selected line's text to edit. `None` for an older
    /// version, whose lines and claims can't be acted on.
    line_editor: Option<Entity<TextareaState>>,
}

impl RenderOnce for Inspector {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let selected_line = self
            .inspection
            .line
            .and_then(|line| self.resume.lines.iter().find(|each| each.id == line));

        let source = match selected_line {
            Some(line) => self.sources(line, cx).into_any_element(),
            None => v_flex()
                .gap_2()
                .child(caption("Select a line to see the facts it came from.", cx))
                .when(arrow_keys_used(cx), |this| {
                    this.child(key_hint(&["↑", "↓"], "move between lines", cx))
                })
                .into_any_element(),
        };

        let claims = &self.inspection.claims;
        let unsupported = if claims.is_empty() {
            caption("Nothing kept off. Every line is backed by a fact.", cx).into_any_element()
        } else {
            v_flex()
                .gap_2()
                .child(
                    div()
                        .id("left-out-reassurance")
                        .test_support()
                        .child(caption(
                            "The facts don't back these, so Kron didn't put them on the résumé.",
                            cx,
                        )),
                )
                .children(
                    claims
                        .iter()
                        .enumerate()
                        .map(|(index, claim)| self.unsupported_claim(index, claim, cx)),
                )
                .into_any_element()
        };

        let theme = cx.theme();
        v_flex()
            .id("inspector")
            .test_support()
            .size_full()
            .bg(theme.popover)
            .border_l_1()
            .border_color(theme.border)
            .child(
                div()
                    .id("inspector-source")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .px_5()
                    .py_4()
                    .child(heading("Source", None, cx))
                    .child(source),
            )
            .child(
                div()
                    .id("inspector-unsupported")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .px_5()
                    .py_4()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(heading("Kept off your résumé", Some(claims.len()), cx))
                    .child(unsupported),
            )
    }
}

impl Inspector {
    pub fn new(
        database: Entity<Database>,
        resume: Rc<ShownResume>,
        inspection: Rc<Inspection>,
        line_editor: Option<Entity<TextareaState>>,
    ) -> Self {
        Self {
            database,
            resume,
            inspection,
            line_editor,
        }
    }

    fn sources(&self, line: &ShownLine, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let edited = line.is_edited().then(|| {
            let (text, color): (SharedString, _) = match &self.inspection.edit_problem {
                Some(reason) => (
                    format!(
                        "{}. Your edit stays as you wrote it: check it's true of you, or revert.",
                        unsupported_reason(reason)
                    )
                    .into(),
                    theme.danger,
                ),
                None => (
                    "You edited this line after it was written. Check it still says only \
                     what its facts say."
                        .into(),
                    theme.warning,
                ),
            };
            notice(text, color)
        });
        v_flex()
            .gap_3()
            .when_some(self.line_editor.as_ref(), |this, editor| {
                this.child(self.line_editor(line, editor, cx))
            })
            .children(edited)
            .children(self.new_words(line, cx))
            .when(
                self.inspection
                    .facts
                    .iter()
                    .any(|cited| cited.words.is_some()),
                |this| {
                    this.child(caption(
                        "Marked in each fact: the words this line used.",
                        cx,
                    ))
                },
            )
            .children(self.inspection.facts.iter().map(|cited| {
                match &cited.fact {
                    Some(fact) => fact_card(
                        fact,
                        cited.words.as_deref(),
                        self.resume.change(cited.id),
                        cx,
                    )
                    .into_any_element(),
                    None => notice(
                        "This line cites a fact that no longer exists.",
                        theme.danger,
                    )
                    .into_any_element(),
                }
            }))
    }

    /// The line's text to edit, saved on Enter or on leaving it, and once
    /// edited, what was generated with a way back to it.
    fn line_editor(
        &self,
        line: &ShownLine,
        editor: &Entity<TextareaState>,
        cx: &App,
    ) -> impl IntoElement {
        let database = self.database.clone();
        let id = line.id;
        v_flex()
            .gap_1()
            .child(div().key_context(LINE_EDITOR_CONTEXT).child(text_field(
                Textarea::new(editor),
                editor,
                cx,
            )))
            .when(line.is_edited(), |this| {
                this.child(
                    h_flex()
                        .gap_2()
                        .items_start()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(caption(format!("Written as “{}”", line.generated), cx)),
                        )
                        .child(
                            Button::new("revert-line")
                                .label("Revert")
                                .icon(IconName::Undo2)
                                .ghost()
                                .with_size(COMPACT)
                                .on_click(move |_, _, cx| {
                                    database
                                        .read(cx)
                                        .queue(move |write| commands::revert_line(write, id));
                                }),
                        ),
                )
            })
    }

    /// Whether every word of the line is in its facts, or which aren't,
    /// marked as they are on the page: a fair rewording has some, so
    /// they're for the user to check, not errors.
    fn new_words(&self, line: &ShownLine, cx: &App) -> Option<impl IntoElement> {
        let facts: Vec<&str> = self
            .inspection
            .facts
            .iter()
            .filter_map(|cited| cited.fact.as_ref())
            .map(|fact| fact.text.as_str())
            .collect();
        if facts.is_empty() {
            return None;
        }
        let new = verifier::new_words(&line.text, &facts);
        if new.is_empty() {
            return Some(
                caption("Checked: every word of this line is in its facts.", cx).into_any_element(),
            );
        }
        let theme = cx.theme();
        let highlight = HighlightStyle {
            color: Some(theme.foreground),
            background_color: Some(theme.warning.opacity(0.25)),
            underline: Some(UnderlineStyle {
                thickness: px(2.),
                color: Some(theme.warning),
                wavy: false,
            }),
            ..Default::default()
        };
        Some(
            v_flex()
                .gap_1()
                .child(caption(
                    "Reworded: the marked words aren't in its facts. Check they're true of you.",
                    cx,
                ))
                .child(
                    div()
                        .p_2()
                        .rounded(theme.radius)
                        .bg(theme.background)
                        .text_sm()
                        .child(
                            StyledText::new(line.text.clone())
                                .with_highlights(new.into_iter().map(|range| (range, highlight))),
                        ),
                )
                .into_any_element(),
        )
    }

    /// The claim, why it was left out, and what the user can do about it:
    /// add it as a fact, or show the hidden fact it needed. Once they have,
    /// it says so, and that regenerating would use it.
    fn unsupported_claim(&self, index: usize, claim: &Claim, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let hidden_fact = match claim.reason {
            UnsupportedReason::UsesHiddenFact(fact) => Some(fact),
            _ => None,
        };
        let resolved = claim
            .added_as
            .or(hidden_fact.filter(|_| claim.hidden_fact_shown));

        let reason = claim_reason(claim, self.line_editor.is_some());
        let action = match (resolved, hidden_fact) {
            (Some(fact), _) => show_in_facts_button(("show-claim-fact", index), fact),
            (None, Some(fact)) => {
                let database = self.database.clone();
                Button::new(("show-hidden-fact", index))
                    .label("Show fact")
                    .icon(IconName::Eye)
                    .outline()
                    .with_size(COMPACT)
                    .tooltip("Lets résumés use it again")
                    .on_click(move |_, _, cx| {
                        database
                            .read(cx)
                            .queue(move |write| commands::set_hidden(write, fact, false));
                    })
            }
            (None, None) => {
                let database = self.database.clone();
                let claim = claim.id;
                Button::new(("add-fact", index))
                    .label("Add as fact")
                    .outline()
                    .with_size(COMPACT)
                    .on_click(move |_, _, cx| {
                        database.read(cx).queue(move |write| {
                            commands::add_claim_as_fact(write, claim).map(drop)
                        });
                    })
            }
        };

        card(cx)
            .gap_1()
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .when(resolved.is_none(), |this| this.line_through())
                    .child(claim.text.clone()),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(reason),
            )
            .when(self.line_editor.is_some(), |this| {
                this.child(h_flex().child(action))
            })
            .into_any_element()
    }
}

/// What the inspector shows of a résumé beyond its lines: the selected
/// line's facts, and the claims left out of it.
pub struct Inspection {
    resume: ResumeId,
    pub(super) line: Option<LineId>,
    /// The selected line's facts, in the order it cites them.
    pub(super) facts: Vec<CitedFact>,
    /// What the selected line says that its facts don't, once the user
    /// edited it.
    pub(super) edit_problem: Option<UnsupportedReason>,
    pub(super) claims: Vec<Claim>,
}

pub(super) struct CitedFact {
    pub(super) id: FactId,
    /// `None` once it's deleted.
    pub(super) fact: Option<InspectedFact>,
    /// The words of it the line was written from, as the generator copied
    /// them, where it gave them.
    pub(super) words: Option<String>,
}

pub(super) struct InspectedFact {
    id: FactId,
    pub(super) kind: FactKind,
    pub(super) text: String,
    pub(super) hidden: bool,
    pub(super) review: Option<Review>,
    pub(super) entry: Option<String>,
    pub(super) sources: Vec<Source>,
}

pub(super) struct Claim {
    pub(super) id: ClaimId,
    pub(super) text: String,
    /// A hidden fact it relies on counts as the fact merged into since.
    pub(super) reason: UnsupportedReason,
    /// The fact the user added from it, if they did.
    pub(super) added_as: Option<FactId>,
    /// The hidden fact it relies on has been shown again.
    pub(super) hidden_fact_shown: bool,
}

impl Inspection {
    pub fn read(
        connection: &Connection,
        resume: &ShownResume,
        line: Option<LineId>,
    ) -> Result<Self, Error> {
        let selected = line.and_then(|line| resume.lines.iter().find(|each| each.id == line));
        let cites = selected.map_or(&[][..], |line| &line.cites);
        let mut facts = Vec::new();
        for &fact in cites {
            let words = match line {
                Some(line) => connection
                    .prepare_cached(
                        "SELECT words FROM line_citations WHERE line_id = ?1 AND fact_id = ?2",
                    )?
                    .query_row((line.0, fact.0), |row| row.get(0))
                    .optional()?
                    .flatten(),
                None => None,
            };
            facts.push(CitedFact {
                id: fact,
                fact: inspected_fact(connection, fact)?,
                words,
            });
        }
        let edit_problem = selected.filter(|line| line.is_edited()).and_then(|line| {
            let cited = || {
                facts
                    .iter()
                    .filter_map(|cited| cited.fact.as_ref().map(|fact| (cited.id, fact)))
            };
            let given: Vec<GivenFact> = cited()
                .map(|(id, fact)| GivenFact {
                    id,
                    text: &fact.text,
                    hidden: fact.hidden,
                    entry: None,
                })
                .collect();
            let dates: Vec<&str> = cited()
                .filter(|(_, fact)| fact.kind == FactKind::Date)
                .map(|(_, fact)| fact.text.as_str())
                .collect();
            generation::check_edit(&line.text, cites, &given, &dates)
        });
        Ok(Self {
            resume: resume.id,
            line,
            facts,
            edit_problem,
            claims: claims(connection, resume.id)?,
        })
    }

    /// For when it couldn't be read: nothing to show.
    pub fn empty(resume: ResumeId, line: Option<LineId>) -> Self {
        Self {
            resume,
            line,
            facts: Vec::new(),
            edit_problem: None,
            claims: Vec::new(),
        }
    }

    pub fn is_of(&self, resume: ResumeId, line: Option<LineId>) -> bool {
        self.resume == resume && self.line == line
    }
}

fn inspected_fact(connection: &Connection, fact: FactId) -> Result<Option<InspectedFact>, Error> {
    let row = connection
        .prepare_cached(
            "SELECT kind, text, hidden, review, review_note, entry_id FROM facts
             WHERE id = ?1 AND deleted_at IS NULL",
        )?
        .query_row([fact.0], |row| {
            let review: Option<ReviewReason> = row.get(3)?;
            Ok((
                row.get::<_, FactKind>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, bool>(2)?,
                review.map(|reason| (reason, row.get::<_, Option<String>>(4))),
                row.get::<_, Option<Uuid>>(5)?,
            ))
        })
        .optional()?;
    let Some((kind, text, hidden, review, entry)) = row else {
        return Ok(None);
    };
    let review = match review {
        Some((reason, note)) => Some(Review {
            reason,
            note: note?,
        }),
        None => None,
    };
    let entry = match entry {
        Some(entry) => entry_label(connection, EntryId(entry))?,
        None => None,
    };
    Ok(Some(InspectedFact {
        id: fact,
        kind,
        text,
        hidden,
        review,
        entry,
        sources: sources(connection, fact)?,
    }))
}

/// The claims the generator left out of the résumé, in order.
fn claims(connection: &Connection, resume: ResumeId) -> Result<Vec<Claim>, Error> {
    type Row = (
        Uuid,
        String,
        String,
        Option<String>,
        Option<u16>,
        Option<Uuid>,
        Option<Uuid>,
        Option<String>,
    );
    let rows: Vec<Row> = connection
        .prepare_cached(
            "SELECT id, text, reason, figure, year, hidden_fact_id, added_as, word
             FROM unsupported_claims
             WHERE generation_id = ?1 AND deleted_at IS NULL
             ORDER BY sort_key",
        )?
        .query_map([resume.0], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
                row.get(7)?,
            ))
        })?
        .collect::<Result<_, _>>()?;
    let mut claims = Vec::new();
    for (id, text, reason, figure, year, hidden_fact, added_as, word) in rows {
        let mut hidden_fact_shown = false;
        let reason = match (reason.as_str(), figure, year, hidden_fact) {
            ("invented_figure", Some(figure), _, _) => UnsupportedReason::InventedFigure(figure),
            ("invented_year", _, Some(year), _) => UnsupportedReason::InventedYear(year),
            ("no_supporting_fact", ..) => UnsupportedReason::NoSupportingFact,
            ("other_entry", ..) => UnsupportedReason::OtherEntry,
            ("dropped_qualifier", ..) if let Some(word) = word.clone() => {
                UnsupportedReason::DroppedQualifier(word)
            }
            ("added_qualifier", ..) if let Some(word) = word.clone() => {
                UnsupportedReason::AddedQualifier(word)
            }
            ("job_echo", ..) if let Some(word) = word.clone() => UnsupportedReason::JobEcho(word),
            ("says_more", ..) if let Some(words) = word.clone() => {
                UnsupportedReason::SaysMore(words)
            }
            ("uses_hidden_fact", _, _, Some(fact)) => {
                let fact = root(connection, fact)?;
                hidden_fact_shown = connection
                    .prepare_cached(
                        "SELECT hidden FROM facts WHERE id = ?1 AND deleted_at IS NULL",
                    )?
                    .query_row([fact.0], |row| row.get::<_, bool>(0))
                    .optional()?
                    == Some(false);
                UnsupportedReason::UsesHiddenFact(fact)
            }
            (reason, ..) => {
                return Err(Error::Misuse(format!(
                    "unsupported_claims.reason: {reason}"
                )));
            }
        };
        let added_as = match added_as {
            Some(fact) => Some(root(connection, fact)?),
            None => None,
        };
        claims.push(Claim {
            id: ClaimId(id),
            text,
            reason,
            added_as,
            hidden_fact_shown,
        });
    }
    Ok(claims)
}

/// The fact at the end of `fact`'s chain of merges: itself, unless it was
/// merged into another.
fn root(connection: &Connection, fact: Uuid) -> Result<FactId, Error> {
    let mut statement = connection.prepare_cached("SELECT merged_into FROM facts WHERE id = ?1")?;
    let mut fact = fact;
    for _ in 0..MERGE_DEPTH {
        let merged_into: Option<Uuid> = statement
            .query_row([fact], |row| row.get(0))
            .optional()?
            .flatten();
        match merged_into {
            Some(into) => fact = into,
            None => break,
        }
    }
    Ok(FactId(fact))
}

/// `fact`'s card, with the `words` of it a line used marked.
fn fact_card(
    fact: &InspectedFact,
    words: Option<&str>,
    change: Option<FactChange>,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    let used = HighlightStyle {
        background_color: Some(theme.primary.opacity(0.15)),
        underline: Some(UnderlineStyle {
            thickness: px(1.),
            color: Some(theme.primary),
            wavy: false,
        }),
        ..Default::default()
    };
    let marked = words.map_or_else(Vec::new, |words| quoted_ranges(&fact.text, words));
    let changed = change.map(|change| match change {
        FactChange::Hidden => {
            "You hid this fact after the résumé was written. Write again to leave it out."
        }
        FactChange::Shown => {
            "You showed this fact again after the résumé was written, which left it out. \
             Write again to use it."
        }
        FactChange::Reworded => {
            "You reworded this fact after the résumé was written. Write again to use the \
             new wording."
        }
    });
    let fact_id = fact.id;

    card(cx)
        .gap_1p5()
        .child(
            h_flex()
                .justify_between()
                .child(caption(fact_kind_label(fact.kind), cx))
                .child(fact_status(fact.review.is_some(), fact.hidden, cx)),
        )
        .child(
            div().text_sm().child(
                StyledText::new(fact.text.clone())
                    .with_highlights(marked.into_iter().map(|range| (range, used))),
            ),
        )
        .when_some(fact.entry.clone(), |this, entry| {
            this.child(caption(entry, cx))
        })
        .when_some(changed, |this, changed| {
            this.child(notice(changed, theme.warning))
        })
        .when_some(fact.review.as_ref(), |this, review| {
            this.child(notice(
                format!("Check this: {}", review.description()),
                theme.warning,
            ))
        })
        .children(fact.sources.iter().map(|source| source_excerpt(source, cx)))
        .child(h_flex().child(show_in_facts_button(
            SharedString::from(format!("show-fact-{}", fact_id.0)),
            fact_id,
        )))
}

/// Where `text` has `words`, ignoring case, each part on its own where the
/// generator left a gap with "…" or "...". Nothing, once the fact was
/// reworded so that it no longer has them.
fn quoted_ranges(text: &str, words: &str) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = words
        .split('…')
        .flat_map(|part| part.split("..."))
        .map(|part| {
            part.trim_matches(|character: char| character.is_whitespace() || character == ',')
        })
        .filter(|part| !part.is_empty())
        .filter_map(|part| {
            text.char_indices().find_map(|(start, _)| {
                let mut end = start;
                let mut rest = text[start..].chars();
                for wanted in part.chars() {
                    let found = rest.next()?;
                    if !found.to_lowercase().eq(wanted.to_lowercase()) {
                        return None;
                    }
                    end += found.len_utf8();
                }
                Some(start..end)
            })
        })
        .collect();
    // Drawn in order, and never twice over.
    ranges.sort_by_key(|range| range.start);
    let mut end = 0;
    ranges.retain(|range| {
        let apart = range.start >= end;
        if apart {
            end = range.end;
        }
        apart
    });
    ranges
}

fn show_in_facts_button(id: impl Into<ElementId>, fact: FactId) -> Button {
    Button::new(id)
        .label("Show in Facts")
        .ghost()
        .with_size(COMPACT)
        .on_click(move |_, window, cx| window.dispatch_action(Box::new(ShowFact { fact }), cx))
}

/// Why `claim` was left out, or what the user did about it. Where they can
/// act on it, one no fact backs says how to use it: steering can't put a
/// claim on the page, a fact can.
fn claim_reason(claim: &Claim, can_act: bool) -> SharedString {
    if claim.added_as.is_some() {
        return "Added to your facts. Write again to use it.".into();
    }
    match claim.reason {
        UnsupportedReason::UsesHiddenFact(_) if claim.hidden_fact_shown => {
            "You showed the fact it needs again. Write again to use it.".into()
        }
        UnsupportedReason::UsesHiddenFact(_) => unsupported_reason(&claim.reason).into(),
        _ if can_act => format!(
            "{}. If it's true, add it as a fact and write again.",
            unsupported_reason(&claim.reason)
        )
        .into(),
        _ => unsupported_reason(&claim.reason).into(),
    }
}

fn unsupported_reason(reason: &UnsupportedReason) -> String {
    match reason {
        UnsupportedReason::InventedFigure(figure) => {
            format!("“{figure}” isn't in any of your facts")
        }
        UnsupportedReason::InventedYear(year) => format!("{year} isn't in any of your facts"),
        UnsupportedReason::NoSupportingFact => "No fact supports this".into(),
        UnsupportedReason::UsesHiddenFact(_) => "Relies on a fact you hid".into(),
        UnsupportedReason::OtherEntry => "Mixes in work from another job".into(),
        UnsupportedReason::DroppedQualifier(word) => {
            format!("Leaves out “{word}” from your fact")
        }
        UnsupportedReason::AddedQualifier(word) => format!("“{word}” isn't in any of your facts"),
        UnsupportedReason::JobEcho(word) => {
            format!("“{word}” is from the job ad, not your facts")
        }
        UnsupportedReason::SaysMore(words) => format!("“{words}” says more than your facts"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_left_out_claim_says_how_to_use_it_where_it_can_be_added() {
        let claim = |reason, added_as, hidden_fact_shown| Claim {
            id: ClaimId(Uuid::nil()),
            text: "Fixed the flaky deploys.".into(),
            reason,
            added_as,
            hidden_fact_shown,
        };
        let fact = FactId(Uuid::nil());
        let unbacked = claim(UnsupportedReason::NoSupportingFact, None, false);
        assert_eq!(
            claim_reason(&unbacked, true),
            "No fact supports this. If it's true, add it as a fact and write again."
        );
        assert_eq!(
            claim_reason(&unbacked, false),
            "No fact supports this",
            "an older version's claims can't be acted on"
        );
        assert_eq!(
            claim_reason(
                &claim(UnsupportedReason::NoSupportingFact, Some(fact), false),
                true
            ),
            "Added to your facts. Write again to use it."
        );
        assert_eq!(
            claim_reason(
                &claim(UnsupportedReason::UsesHiddenFact(fact), None, false),
                true
            ),
            "Relies on a fact you hid",
            "showing the fact is its way back, not adding one"
        );
    }

    #[test]
    fn the_words_a_line_used_are_found_in_its_fact_whatever_their_case() {
        let fact = "Led the move from nightly batch exports to a streaming integration.";
        let marked = |words| {
            quoted_ranges(fact, words)
                .into_iter()
                .map(|range| &fact[range])
                .collect::<Vec<_>>()
        };
        assert_eq!(marked("led the move"), ["Led the move"]);
        assert_eq!(
            marked("Led the move … a streaming integration"),
            ["Led the move", "a streaming integration"],
            "each part on its own"
        );
        assert_eq!(
            marked("streaming integration... the move"),
            ["the move", "streaming integration"]
        );
        assert_eq!(
            marked("Led the move…the move"),
            ["Led the move"],
            "never twice over"
        );
        assert!(
            marked("a Kafka pipeline").is_empty(),
            "once the fact no longer has them"
        );
    }
}
