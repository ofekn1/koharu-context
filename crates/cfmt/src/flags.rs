//! A line's flags: notes for the user on a text block, each from the check
//! that raised it. The MCP server's `flag_lines` raises them as the agent; stale lines and the
//! checks after Write add to the same list, as the overflow check is to, rather than each keep its
//! own.
//!
//! They are the fork's own component, `cfmt.flags`, beside the tags on the block's text content
//! entity, so they save with the chapter, go through its undo and are the same for the window and
//! the agent. They are not a field on [`crate::tags::Tags`], which stays at its revision. Not to be
//! confused with [`crate::tags::Flag`], Koharu's doubts, which are worked out from the block and
//! never stored.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context as _, Result, bail};
use koharu_scene::{Component, EntityId, Patch, Snapshot, ValidationContext};
use revision::revisioned;
use serde::{Deserialize, Serialize};
use specta::Type;

/// The longest note, in characters.
pub const MAX_NOTE: usize = 2000;
/// What a note left in Read mode with nothing typed says.
const BLANK_NOTE: &str = "Look at this line";
/// The most flags one line holds.
const MAX_FLAGS: usize = 32;

/// The check that raised a flag. Stored by position, so new ones go at the end and none is ever
/// removed or reordered.
#[revisioned(revision = 1)]
#[derive(
    Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize, Type,
)]
#[serde(rename_all = "snake_case")]
pub enum Check {
    /// An agent over MCP, with `flag_lines`.
    Agent,
    /// Stale lines: the line's English is for Japanese that has changed since its run.
    Stale,
    /// A check after Write: a glossary entry's Japanese is in the line, and its English isn't.
    Glossary,
    /// A check after Write: Japanese left in the English, or the line not translated.
    Japanese,
    /// A check after Write: a line Send translates has no English.
    Empty,
    /// A check after Write: "..." and "…" mixed in one chapter.
    Ellipsis,
    /// A check after Write: the line still holds stage 1's draft.
    Draft,
    /// The overflow check: the English overflows its box, or is set below a readable size.
    Overflow,
    /// The user's own note from Read mode, one a line.
    Reader,
}

impl Check {
    /// Its name, as the read and the history spell it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Stale => "stale",
            Self::Glossary => "glossary",
            Self::Japanese => "japanese",
            Self::Empty => "empty",
            Self::Ellipsis => "ellipsis",
            Self::Draft => "draft",
            Self::Overflow => "overflow",
            Self::Reader => "reader",
        }
    }

    /// A computed check owns its flags: each run replaces them, so a line that passes loses its
    /// flag, and none is cleared by hand. A note stays until the user clears it.
    pub fn computed(self) -> bool {
        match self {
            Self::Agent | Self::Reader => false,
            Self::Stale
            | Self::Glossary
            | Self::Japanese
            | Self::Empty
            | Self::Ellipsis
            | Self::Draft
            | Self::Overflow => true,
        }
    }

    /// Whether its flag can be answered *Not a problem*: the computed checks that judge a
    /// line's words, so the answer holds for as long as the words do. The overflow check judges
    /// the lettering, which a box or font change moves without the words changing, and a note is
    /// the user's to clear.
    pub fn answerable(self) -> bool {
        match self {
            Self::Stale
            | Self::Glossary
            | Self::Japanese
            | Self::Empty
            | Self::Ellipsis
            | Self::Draft => true,
            Self::Agent | Self::Overflow | Self::Reader => false,
        }
    }
}

/// One run of a computed check: the lines it covered, and the note for each it flags.
#[derive(Clone, Debug, PartialEq)]
pub struct Checked {
    pub check: Check,
    pub lines: BTreeSet<EntityId>,
    pub notes: BTreeMap<EntityId, String>,
}

#[revisioned(revision = 1)]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, Type)]
pub struct LineFlag {
    pub check: Check,
    /// What to look at, for the user.
    pub note: String,
}

/// Every flag on one block, oldest first. A block with none has no component.
#[revisioned(revision = 1)]
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, Type)]
pub struct LineFlags {
    pub flags: Vec<LineFlag>,
}

impl Component for LineFlags {
    const KIND: &'static str = "cfmt.flags";

    fn validate(&self, _context: &ValidationContext<'_>) -> koharu_scene::Result<()> {
        let ok = !self.flags.is_empty()
            && self.flags.len() <= MAX_FLAGS
            && self.flags.iter().all(|flag| {
                !flag.note.trim().is_empty()
                    && flag.note.chars().count() <= MAX_NOTE
                    && !flag.note.contains('\0')
            });
        if ok {
            Ok(())
        } else {
            Err(koharu_scene::Error::Invalid(
                "a line's flags need 1 to 32 notes, none blank".into(),
            ))
        }
    }
}

/// A check's flag answered *Not a problem*, with the line's words it was answered on.
#[revisioned(revision = 1)]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub check: Check,
    pub japanese: String,
    pub english: String,
}

/// The answered checks on one block, one answer a check. Beside its flags rather than in
/// [`LineFlags`], which a block holds only while something is flagged. A block with none has no
/// component.
#[revisioned(revision = 1)]
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct LineAnswers {
    pub answers: Vec<Answer>,
}

impl Component for LineAnswers {
    const KIND: &'static str = "cfmt.answers";

    fn validate(&self, _context: &ValidationContext<'_>) -> koharu_scene::Result<()> {
        let checks = self
            .answers
            .iter()
            .map(|answer| answer.check)
            .collect::<BTreeSet<_>>();
        let ok = !self.answers.is_empty()
            && checks.len() == self.answers.len()
            && checks.iter().all(|check| check.answerable());
        if ok {
            Ok(())
        } else {
            Err(koharu_scene::Error::Invalid(
                "a line's answers need one or more answerable checks, each once".into(),
            ))
        }
    }
}

fn content(snapshot: &Snapshot, layer: EntityId) -> Result<EntityId> {
    Ok(snapshot
        .text_layer(layer)
        .with_context(|| format!("{layer} isn't a text block"))?
        .content()?
        .id())
}

/// The flags on a text content entity, oldest first.
pub fn read(snapshot: &Snapshot, content: EntityId) -> Result<Vec<LineFlag>> {
    Ok(snapshot
        .component::<LineFlags>(content)?
        .map(|flags| flags.flags)
        .unwrap_or_default())
}

/// The patch that adds a flag to `layer`'s block. The same check's same note twice is refused.
pub fn raise(snapshot: &Snapshot, layer: EntityId, check: Check, note: &str) -> Result<Patch> {
    let content = content(snapshot, layer)?;
    let note = note.trim();
    if note.is_empty() {
        bail!("give the flag a note for the user");
    }
    if note.chars().count() > MAX_NOTE {
        bail!("the note is longer than {MAX_NOTE} characters");
    }
    let mut flags = read(snapshot, content)?;
    let flag = LineFlag {
        check,
        note: note.to_owned(),
    };
    if flags.contains(&flag) {
        bail!("the line has that flag already");
    }
    if flags.len() >= MAX_FLAGS {
        bail!("the line has {MAX_FLAGS} flags already: clear some first");
    }
    flags.push(flag);
    Ok(snapshot.patch(|edit| edit.set(content, &LineFlags { flags }))?)
}

/// The patch that leaves the user's note from Read mode on `layer`'s block, in place of the one it
/// has. A blank note says only to look at the line. None when the block has that note already.
pub fn leave_note(snapshot: &Snapshot, layer: EntityId, note: &str) -> Result<Option<Patch>> {
    let content = content(snapshot, layer)?;
    let note = match note.trim() {
        "" => BLANK_NOTE,
        note => note,
    };
    if note.chars().count() > MAX_NOTE {
        bail!("the note is longer than {MAX_NOTE} characters");
    }
    let held = read(snapshot, content)?;
    let flag = LineFlag {
        check: Check::Reader,
        note: note.to_owned(),
    };
    let flags = put(held.clone(), Check::Reader, Some(flag.clone()));
    if flags == held {
        if held.contains(&flag) {
            return Ok(None);
        }
        bail!("the line has {MAX_FLAGS} flags already: clear some first");
    }
    Ok(Some(
        snapshot.patch(|edit| edit.set(content, &LineFlags { flags }))?,
    ))
}

/// The patch that clears `flag` from `layer`'s block, or None when the block hasn't it (another
/// clear got there first).
pub fn clear(snapshot: &Snapshot, layer: EntityId, flag: &LineFlag) -> Result<Option<Patch>> {
    if flag.check.computed() {
        bail!(
            "the {} check's flags go when the line passes it",
            flag.check.name()
        );
    }
    let content = content(snapshot, layer)?;
    let mut flags = read(snapshot, content)?;
    let Some(index) = flags.iter().position(|listed| listed == flag) else {
        return Ok(None);
    };
    flags.remove(index);
    Ok(Some(snapshot.patch(|edit| {
        if flags.is_empty() {
            edit.remove::<LineFlags>(content)
        } else {
            edit.set(content, &LineFlags { flags })
        }
    })?))
}

/// A text content entity's Japanese and English, as an answer holds them.
fn words(snapshot: &Snapshot, content: EntityId) -> Result<(String, String)> {
    let content = snapshot.text_content(content)?;
    Ok((
        content
            .source()?
            .map(|source| source.text.value)
            .unwrap_or_default(),
        content
            .translation()?
            .map(|translation| translation.text.value)
            .unwrap_or_default(),
    ))
}

/// The answers on a text content entity that still hold: those given on its words as they are.
pub fn answered(snapshot: &Snapshot, content: EntityId) -> Result<Vec<Answer>> {
    let Some(held) = snapshot.component::<LineAnswers>(content)? else {
        return Ok(Vec::new());
    };
    let (japanese, english) = words(snapshot, content)?;
    Ok(held
        .answers
        .into_iter()
        .filter(|answer| answer.japanese == japanese && answer.english == english)
        .collect())
}

/// The patch that answers `layer`'s flag of `check` *Not a problem*: the flag goes, and the
/// check raises it again only once the line's Japanese or English changes. None when the line
/// hasn't the flag (it passed, or another answer got there first).
pub fn answer(snapshot: &Snapshot, layer: EntityId, check: Check) -> Result<Option<Patch>> {
    if !check.answerable() {
        bail!(
            "the {} check's flags can't be answered: {}",
            check.name(),
            match check {
                Check::Overflow => "fit the English in its box, and the flag goes",
                _ => "clear the note instead",
            }
        );
    }
    let content = content(snapshot, layer)?;
    let mut flags = read(snapshot, content)?;
    let Some(index) = flags.iter().position(|flag| flag.check == check) else {
        return Ok(None);
    };
    flags.remove(index);
    let (japanese, english) = words(snapshot, content)?;
    let mut answers = answered(snapshot, content)?;
    answers.retain(|answer| answer.check != check);
    answers.push(Answer {
        check,
        japanese,
        english,
    });
    Ok(Some(snapshot.patch(|edit| {
        if flags.is_empty() {
            edit.remove::<LineFlags>(content)?;
        } else {
            edit.set(content, &LineFlags { flags })?;
        }
        edit.set(content, &LineAnswers { answers })
    })?))
}

/// `flags` with exactly one flag of `check`, `wanted`'s, or none. The flag keeps its place among
/// the others, so a run that finds the same leaves the line. A line already holding the most flags
/// gets no new one.
fn put(held: Vec<LineFlag>, check: Check, wanted: Option<LineFlag>) -> Vec<LineFlag> {
    let mut flags = Vec::with_capacity(held.len() + 1);
    let mut placed = false;
    for flag in held {
        if flag.check != check {
            flags.push(flag);
        } else if let Some(wanted) = wanted.as_ref().filter(|_| !placed) {
            flags.push(wanted.clone());
            placed = true;
        }
    }
    if let Some(wanted) = wanted.filter(|_| !placed && flags.len() < MAX_FLAGS) {
        flags.push(wanted);
    }
    flags
}

/// The patch that sets each computed check's flags from its run: each line it covered holds
/// exactly one flag of the check, with its note, or none when the run has no note for it or the
/// line's words answered it. An answer on words the line no longer has goes, so the check
/// is the line's again. Other checks' flags stay. Empty when every line is right already.
pub fn replace(snapshot: &Snapshot, checked: &[Checked]) -> Result<Patch> {
    let contents = checked
        .iter()
        .flat_map(|run| run.lines.iter().copied())
        .collect::<BTreeSet<_>>();
    let mut changed = Vec::new();
    let mut lapsed = Vec::new();
    for content in contents {
        let held = read(snapshot, content)?;
        let answers = answered(snapshot, content)?;
        let stored = snapshot
            .component::<LineAnswers>(content)?
            .map_or(0, |held| held.answers.len());
        if answers.len() != stored {
            lapsed.push((content, answers.clone()));
        }
        let mut flags = held.clone();
        for run in checked.iter().filter(|run| run.lines.contains(&content)) {
            let answered = answers.iter().any(|answer| answer.check == run.check);
            let wanted = run
                .notes
                .get(&content)
                .filter(|_| !answered)
                .map(|note| LineFlag {
                    check: run.check,
                    note: note.clone(),
                });
            flags = put(flags, run.check, wanted);
        }
        if flags != held {
            changed.push((content, flags));
        }
    }
    Ok(snapshot.patch(|edit| {
        for (content, flags) in changed {
            if flags.is_empty() {
                edit.remove::<LineFlags>(content)?;
            } else {
                edit.set(content, &LineFlags { flags })?;
            }
        }
        for (content, answers) in lapsed {
            if answers.is_empty() {
                edit.remove::<LineAnswers>(content)?;
            } else {
                edit.set(content, &LineAnswers { answers })?;
            }
        }
        Ok(())
    })?)
}

#[cfg(test)]
mod tests {
    use koharu_scene::{At, Cause, Origin, PageDraft, Session, Step, TextLayout, TextLayoutKind};

    use super::*;

    async fn block(session: &mut Session) -> EntityId {
        let mut layer = None;
        let patch = session
            .snapshot()
            .patch(|edit| {
                let page = edit.add_page(PageDraft::new("001", 800.0, 1200.0), At::End)?;
                let content = edit.add_text_content(page, At::End)?;
                layer = Some(edit.add_text_layer(
                    page,
                    At::End,
                    content,
                    &TextLayout {
                        origin: Origin::User,
                        kind: TextLayoutKind::Paragraph,
                        angle_degrees: None,
                    },
                )?);
                Ok(())
            })
            .unwrap();
        session
            .commit(patch, &Cause::user("test"), Step::Own)
            .await
            .unwrap();
        layer.unwrap()
    }

    fn flags(session: &Session, layer: EntityId) -> Vec<LineFlag> {
        let snapshot = session.snapshot();
        read(&snapshot, content(&snapshot, layer).unwrap()).unwrap()
    }

    #[tokio::test]
    async fn flags_are_raised_in_order_undone_and_cleared() {
        let mut session = Session::memory().await.unwrap();
        let layer = block(&mut session).await;
        session
            .commit(
                raise(&session.snapshot(), layer, Check::Agent, " misread kanji ").unwrap(),
                &Cause::user("test"),
                Step::Own,
            )
            .await
            .unwrap();
        session
            .commit(
                raise(&session.snapshot(), layer, Check::Agent, "furigana dropped").unwrap(),
                &Cause::user("test"),
                Step::Own,
            )
            .await
            .unwrap();
        let notes = flags(&session, layer)
            .into_iter()
            .map(|flag| flag.note)
            .collect::<Vec<_>>();
        assert_eq!(notes, ["misread kanji", "furigana dropped"]);
        assert!(raise(&session.snapshot(), layer, Check::Agent, "misread kanji").is_err());
        assert!(raise(&session.snapshot(), layer, Check::Agent, "  ").is_err());

        let misread = flags(&session, layer)[0].clone();
        let cleared = clear(&session.snapshot(), layer, &misread)
            .unwrap()
            .unwrap();
        let cleared = session
            .commit(cleared, &Cause::user("test"), Step::Own)
            .await
            .unwrap();
        assert_eq!(flags(&session, layer)[0].note, "furigana dropped");
        assert!(
            clear(&session.snapshot(), layer, &misread)
                .unwrap()
                .is_none()
        );

        // Undoing the clear brings the flag back where it was.
        session
            .revert(vec![cleared.revision], &Cause::user("test"))
            .await
            .unwrap();
        assert_eq!(flags(&session, layer).len(), 2);
        assert_eq!(flags(&session, layer)[0].note, "misread kanji");
    }

    #[tokio::test]
    async fn a_line_has_one_note_from_read_mode_which_only_a_clear_takes() {
        let mut session = Session::memory().await.unwrap();
        let layer = block(&mut session).await;
        let agent = raise(&session.snapshot(), layer, Check::Agent, "a flag").unwrap();
        let cause = Cause::user("test");
        session.commit(agent, &cause, Step::Own).await.unwrap();
        let notes = |session: &Session| {
            flags(session, layer)
                .into_iter()
                .map(|flag| (flag.check, flag.note))
                .collect::<Vec<_>>()
        };
        let agent = (Check::Agent, "a flag".to_owned());
        // Nothing typed still marks the line, and a second note replaces the first.
        for (typed, held) in [(" ", BLANK_NOTE), (" too formal ", "too formal")] {
            let patch = leave_note(&session.snapshot(), layer, typed)
                .unwrap()
                .unwrap();
            session.commit(patch, &cause, Step::Own).await.unwrap();
            assert_eq!(
                notes(&session),
                [agent.clone(), (Check::Reader, held.to_owned())]
            );
        }
        assert!(
            leave_note(&session.snapshot(), layer, "too formal")
                .unwrap()
                .is_none()
        );
        assert!(leave_note(&session.snapshot(), layer, &"x".repeat(MAX_NOTE + 1)).is_err());
        assert!(answer(&session.snapshot(), layer, Check::Reader).is_err());

        let note = flags(&session, layer)[1].clone();
        let patch = clear(&session.snapshot(), layer, &note).unwrap().unwrap();
        session.commit(patch, &cause, Step::Own).await.unwrap();
        assert_eq!(notes(&session), [agent]);
    }

    #[tokio::test]
    async fn a_computed_check_owns_its_flags_and_leaves_the_notes() {
        let mut session = Session::memory().await.unwrap();
        let layer = block(&mut session).await;
        let content = content(&session.snapshot(), layer).unwrap();
        session
            .commit(
                raise(&session.snapshot(), layer, Check::Agent, "a note").unwrap(),
                &Cause::user("test"),
                Step::Own,
            )
            .await
            .unwrap();
        let run = |notes: &[(EntityId, &str)]| Checked {
            check: Check::Stale,
            lines: BTreeSet::from([content]),
            notes: notes
                .iter()
                .map(|(content, note)| (*content, (*note).to_owned()))
                .collect(),
        };
        let found = run(&[(content, "was はい")]);
        let raised = replace(&session.snapshot(), std::slice::from_ref(&found)).unwrap();
        session
            .commit(raised, &Cause::user("test"), Step::Own)
            .await
            .unwrap();
        let checks = |session: &Session| {
            flags(session, layer)
                .into_iter()
                .map(|flag| (flag.check, flag.note))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            checks(&session),
            [
                (Check::Agent, "a note".to_owned()),
                (Check::Stale, "was はい".to_owned())
            ]
        );
        // The same finding changes nothing, and the user can't clear the check's flag by hand.
        assert!(
            replace(&session.snapshot(), std::slice::from_ref(&found))
                .unwrap()
                .is_empty()
        );
        let stale = flags(&session, layer)[1].clone();
        assert!(clear(&session.snapshot(), layer, &stale).is_err());

        // Two checks in one run each set their own flag, in the order they're given.
        let mut empty = run(&[(content, "no English")]);
        empty.check = Check::Empty;
        let both = replace(&session.snapshot(), &[run(&[]), empty.clone()]).unwrap();
        let both = session
            .commit(both, &Cause::user("test"), Step::Own)
            .await
            .unwrap();
        assert_eq!(
            checks(&session),
            [
                (Check::Agent, "a note".to_owned()),
                (Check::Empty, "no English".to_owned())
            ]
        );
        session
            .revert(vec![both.revision], &Cause::user("test"))
            .await
            .unwrap();

        // The line passes: only the check's own flag goes.
        let passed = replace(&session.snapshot(), &[run(&[])]).unwrap();
        session
            .commit(passed, &Cause::user("test"), Step::Own)
            .await
            .unwrap();
        assert_eq!(checks(&session), [(Check::Agent, "a note".to_owned())]);
    }

    #[tokio::test]
    async fn an_answer_holds_until_the_words_change() {
        use koharu_scene::{Authored, SourceText, Translation};

        let mut session = Session::memory().await.unwrap();
        let layer = block(&mut session).await;
        let content = content(&session.snapshot(), layer).unwrap();
        let write = |session: &Session, english: &str| {
            session
                .snapshot()
                .patch(|edit| {
                    edit.set(
                        content,
                        &SourceText {
                            text: Authored::user("ヴィムは".to_owned()),
                            language: None,
                        },
                    )?;
                    edit.set(
                        content,
                        &Translation {
                            text: Authored::user(english.to_owned()),
                            language: None,
                        },
                    )
                })
                .unwrap()
        };
        let patch = write(&session, "I am");
        session
            .commit(patch, &Cause::user("test"), Step::Own)
            .await
            .unwrap();
        let glossary = Checked {
            check: Check::Glossary,
            lines: BTreeSet::from([content]),
            notes: BTreeMap::from([(content, "Not in the English: Wim (ヴィム)".to_owned())]),
        };
        let run = |session: &Session| replace(&session.snapshot(), std::slice::from_ref(&glossary));
        let raised = run(&session).unwrap();
        session
            .commit(raised, &Cause::user("test"), Step::Own)
            .await
            .unwrap();
        assert!(answer(&session.snapshot(), layer, Check::Overflow).is_err());
        assert!(answer(&session.snapshot(), layer, Check::Agent).is_err());

        let answered = answer(&session.snapshot(), layer, Check::Glossary)
            .unwrap()
            .unwrap();
        let answered = session
            .commit(answered, &Cause::user("test"), Step::Own)
            .await
            .unwrap();
        assert!(flags(&session, layer).is_empty());
        // The same finding on the same words raises nothing, and a second answer has nothing to do.
        assert!(run(&session).unwrap().is_empty());
        assert!(
            answer(&session.snapshot(), layer, Check::Glossary)
                .unwrap()
                .is_none()
        );

        // Undoing the answer brings the flag back.
        session
            .revert(vec![answered.revision], &Cause::user("test"))
            .await
            .unwrap();
        assert_eq!(flags(&session, layer).len(), 1);
        let answered = answer(&session.snapshot(), layer, Check::Glossary)
            .unwrap()
            .unwrap();
        session
            .commit(answered, &Cause::user("test"), Step::Own)
            .await
            .unwrap();

        // New English: the answer lapses and the check flags the line again.
        let patch = write(&session, "I, Wim, am");
        session
            .commit(patch, &Cause::user("test"), Step::Own)
            .await
            .unwrap();
        let raised = run(&session).unwrap();
        session
            .commit(raised, &Cause::user("test"), Step::Own)
            .await
            .unwrap();
        assert_eq!(flags(&session, layer)[0].check, Check::Glossary);
        assert!(
            session
                .snapshot()
                .component::<LineAnswers>(content)
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn the_last_clear_removes_the_component_and_flags_save_with_the_chapter() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("ch.khrproj");
        let layer = {
            let mut session = Session::create(&path).await.unwrap();
            let layer = block(&mut session).await;
            session
                .commit(
                    raise(&session.snapshot(), layer, Check::Agent, "check this").unwrap(),
                    &Cause::user("test"),
                    Step::Own,
                )
                .await
                .unwrap();
            layer
        };
        let mut session = Session::open(&path).await.unwrap();
        let flag = flags(&session, layer).pop().unwrap();
        assert_eq!(flag.check, Check::Agent);
        session
            .commit(
                clear(&session.snapshot(), layer, &flag).unwrap().unwrap(),
                &Cause::user("test"),
                Step::Own,
            )
            .await
            .unwrap();
        let snapshot = session.snapshot();
        let content = content(&snapshot, layer).unwrap();
        assert!(snapshot.component::<LineFlags>(content).unwrap().is_none());
    }
}
