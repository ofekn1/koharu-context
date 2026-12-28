//! A chapter's history, as the MCP server's `chapter_history` and `changes_since` give it to an
//! agent and the Chapter tab's History panel shows it to the user: who changed what and why, and
//! each block's change in the page and block numbers `read_chapter` shows ([`agent::read`]).
//!
//! The scene's history holds operations, not values, so every before and after here comes from
//! reading the chapter at an entry's edges. [`Session::snapshots_at`] gives all of those edges
//! from one walk back from the head, whatever the number of entries.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use anyhow::{Context as _, Result, bail};
use chrono::{DateTime, Local, SecondsFormat};
use koharu_scene::{
    Actor, Cause, Change, Component, ComponentOwner, DetectionAnalysis, EntityChange, EntityId,
    EntityOrigin, Event, Geometry, Group, HistoryEntry, Kind, Note, OcrAnalysis, Outcome, Page,
    RasterLayer, RasterLayerKind, Region, Revision, RunId, Session, Snapshot, SourceText, Step,
    TextContent, TextGroup, TextLayout, TextRole, Translation, Typography, Visibility,
};
use serde::Serialize;
use specta::Type;

use crate::{
    agent::{self, ReadLine, ReadPage},
    flags::{LineAnswers, LineFlags},
    tags::Tags,
};

/// The most block changes one listed history entry gives; the rest are counted on their pages.
/// [`entry`] gives them all.
const ENTRY_BLOCKS: usize = 12;

/// The producers of Koharu's own pipeline stages, which write as Koharu rather than as the user.
const KOHARU_STAGES: &str = "dev.koharu.pipeline.";

/// The block fields an entry compares, by their `read_chapter` names.
const FIELDS: [&str; 9] = [
    "japanese",
    "english",
    "type",
    "speaker",
    "spoken_to",
    "talked_about",
    "reviewed",
    "no_translate",
    "flagged",
];

/// Whose entries to list.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Who {
    /// The user's, the Koharu stages they ran included.
    User,
    Agent,
}

impl Who {
    fn matches(self, by: By) -> bool {
        match self {
            Self::User => matches!(by, By::User | By::Koharu),
            Self::Agent => by == By::Agent,
        }
    }
}

/// Who made an entry.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum By {
    /// The user's own hand, in the window.
    User,
    /// A Koharu stage the user ran from the window, such as Run, or OCR on a Read box.
    Koharu,
    /// An agent over MCP, its runs of Koharu's stages included.
    Agent,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct History {
    /// The chapter's revision now.
    pub head: Revision,
    /// The oldest revision the history reaches.
    pub start: Revision,
    /// Newest first.
    pub entries: Vec<Entry>,
    /// Older entries are left out by the limit.
    pub more: bool,
}

/// One commit, or one run's or tool call's commits folded together. Every field is always
/// there, as the generated bindings need; the MCP tools leave out the empty ones.
#[derive(Clone, Debug, Serialize, Type)]
pub struct Entry {
    /// The revision it ends at.
    pub revision: Revision,
    /// The revision before it.
    pub from: Revision,
    #[specta(type = f64)]
    pub commits: usize,
    /// Local time, of its last commit.
    pub time: String,
    pub actor: By,
    /// The agent's MCP client.
    pub client: Option<String>,
    pub action: String,
    pub reason: Option<String>,
    /// How its run ended, for a run that recorded it.
    pub outcome: Option<Outcome>,
    pub error: Option<String>,
    /// The revisions an undo, rollback or revert took back.
    pub undoes: Vec<Revision>,
    /// The undo revisions a redo took back.
    pub redoes: Vec<Revision>,
    pub restores_to: Option<Revision>,
    #[serde(flatten)]
    pub changes: Changes,
}

/// What changed between two revisions.
#[derive(Clone, Debug, Default, Serialize, Type)]
pub struct Changes {
    pub pages: Vec<PageChanges>,
    /// The project's own components that changed, outside any page.
    pub project: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct PageChanges {
    pub page: EntityId,
    pub label: String,
    pub blocks: Vec<BlockChange>,
    /// Everything else, as a count of what it changed: `blocks added`, `inpaint`, `typography`,
    /// or block changes past an entry's listed ones, such as `english changes`.
    #[specta(type = BTreeMap<String, f64>)]
    pub counts: BTreeMap<String, usize>,
    /// The page's new reading order, when it changed: the numbers its blocks had before, in the
    /// order they're read now. Without the blocks added or removed.
    #[specta(type = Vec<f64>)]
    pub order: Vec<usize>,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct BlockChange {
    /// Its number on the page, as `read_chapter` gives it: after the change, or before it for a
    /// block that's gone.
    #[specta(type = f64)]
    pub block: usize,
    /// The block's text layer.
    pub id: EntityId,
    pub field: &'static str,
    pub before: FieldValue,
    pub after: FieldValue,
    /// Who wrote the text after, for `japanese` and `english`.
    pub by: Option<String>,
    /// The reason of the commit that changed it, when the entry's commits give more than one,
    /// as `set_lines` gives one per line. Otherwise the entry's reason is its.
    pub reason: Option<String>,
}

/// A block field's value, as `read_chapter` shows it: null or text, true or false, or names.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Type)]
#[serde(untagged)]
pub enum FieldValue {
    Text(Option<String>),
    Flag(bool),
    Names(Vec<String>),
}

/// The net change from `revision` to now.
#[derive(Clone, Debug, Serialize)]
pub struct Since {
    pub from: u64,
    pub head: u64,
    /// History entries in between, by who made them.
    pub entries: BTreeMap<By, usize>,
    #[serde(flatten)]
    pub changes: Changes,
}

/// The newest `limit` entries after `since` (or the history's start), of `who` or everyone.
/// Each lists its first [`ENTRY_BLOCKS`] block changes.
pub fn history(
    session: &Session,
    since: Option<Revision>,
    limit: usize,
    who: Option<Who>,
) -> Result<History> {
    let head = session.snapshot().revision();
    let start = session.history_start();
    let since = within(since.unwrap_or(start), start, head)?;
    let outcomes = outcomes(session.history());
    let mut groups = groups(session.history(), since);
    groups.retain(|group| who.is_none_or(|who| who.matches(group.by())));
    let more = groups.len() > limit;
    let groups = groups.split_off(groups.len().saturating_sub(limit));

    let reads = reads(
        session,
        groups
            .iter()
            .flat_map(|group| [group.from(), group.revision()]),
    )?;
    let mut entries = Vec::with_capacity(groups.len());
    for group in groups.iter().rev() {
        let (before, after) = (&reads[&group.from()], &reads[&group.revision()]);
        let mut changes = changes(before, after, &group.changes())?;
        group.block_reasons(before, after, &mut changes);
        cap(&mut changes.pages);
        entries.push(group.entry(&outcomes, changes));
    }
    Ok(History {
        head,
        start,
        entries,
        more,
    })
}

/// The entry that ends at `revision`, with every block change it made.
pub fn entry(session: &Session, revision: Revision) -> Result<Entry> {
    let groups = groups(session.history(), session.history_start());
    let group = ending_at(&groups, revision)?;
    let reads = reads(session, [group.from(), group.revision()])?;
    let (before, after) = (&reads[&group.from()], &reads[&group.revision()]);
    let mut changes = changes(before, after, &group.changes())?;
    group.block_reasons(before, after, &mut changes);
    Ok(group.entry(&outcomes(session.history()), changes))
}

/// The commits of the entry that ends at `revision`, for [`Session::revert`] to take back
/// together: a tool call's release and write, or each page of a run.
pub fn commits(session: &Session, revision: Revision) -> Result<Vec<Revision>> {
    let groups = groups(session.history(), session.history_start());
    Ok(ending_at(&groups, revision)?
        .commits
        .iter()
        .map(|entry| entry.revision)
        .collect())
}

/// What later commits changed again of what the entry ending at `revision` changed, as it is
/// now: why taking the entry back alone conflicts. A field changed and then changed back
/// isn't in it, as it doesn't conflict.
pub fn changed_since(session: &Session, revision: Revision) -> Result<Changes> {
    let all = groups(session.history(), session.history_start());
    let group = ending_at(&all, revision)?;
    let mut reads = reads(session, [group.from(), revision])?;
    let made = changes(&reads[&group.from()], &reads[&revision], &group.changes())?;
    let later = groups(session.history(), revision);
    let later = later
        .iter()
        .flat_map(|group| group.changes())
        .collect::<Vec<_>>();
    let now = Read::new(session.snapshot())?;
    let then = reads.remove(&revision).expect("read at the entry's end");
    let mut since = changes(&then, &now, &later)?;
    since.pages.retain_mut(|page| {
        let Some(made) = made.pages.iter().find(|made| made.page == page.page) else {
            return false;
        };
        page.blocks.retain(|block| {
            made.blocks
                .iter()
                .any(|made| made.id == block.id && made.field == block.field)
        });
        page.counts.retain(|what, _| made.counts.contains_key(what));
        !page.blocks.is_empty() || !page.counts.is_empty()
    });
    since.project.retain(|kind| made.project.contains(kind));
    Ok(since)
}

/// Every block's net change from `revision` to now.
pub fn changes_since(session: &Session, revision: Revision) -> Result<Since> {
    let head = session.snapshot().revision();
    let revision = within(revision, session.history_start(), head)?;
    let groups = groups(session.history(), revision);
    let mut entries = BTreeMap::new();
    for group in &groups {
        *entries.entry(group.by()).or_insert(0) += 1;
    }
    let commits = groups
        .iter()
        .flat_map(|group| group.changes())
        .collect::<Vec<_>>();
    let before = Read::new(session.snapshots_at(&[revision])?.remove(0))?;
    let after = Read::new(session.snapshot())?;
    Ok(Since {
        from: revision.get(),
        head: head.get(),
        entries,
        changes: changes(&before, &after, &commits)?,
    })
}

/// The chapter read at each of `revisions`, from one walk back from the head.
fn reads(
    session: &Session,
    revisions: impl IntoIterator<Item = Revision>,
) -> Result<HashMap<Revision, Read>> {
    let revisions = revisions
        .into_iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    revisions
        .iter()
        .copied()
        .zip(session.snapshots_at(&revisions)?)
        .map(|(revision, snapshot)| Ok((revision, Read::new(snapshot)?)))
        .collect()
}

fn ending_at<'groups, 'history>(
    groups: &'groups [Fold<'history>],
    revision: Revision,
) -> Result<&'groups Fold<'history>> {
    groups
        .iter()
        .find(|group| group.revision() == revision)
        .with_context(|| format!("no history entry ends at revision {revision}"))
}

fn within(revision: Revision, start: Revision, head: Revision) -> Result<Revision> {
    if revision < start {
        bail!(
            "revision {revision} is before this chapter's history, which starts at revision {start}"
        );
    }
    if revision > head {
        bail!("revision {revision} is past this chapter's revision now, {head}");
    }
    Ok(revision)
}

fn outcomes(history: &[HistoryEntry]) -> HashMap<RunId, (Outcome, Option<String>)> {
    history
        .iter()
        .filter_map(|entry| match &entry.event {
            Event::Note(Note::RunEnded {
                run,
                outcome,
                error,
            }) => Some((*run, (*outcome, error.clone()))),
            Event::Commit { .. } => None,
        })
        .collect()
}

/// Commits after `since`, oldest first, with each run's consecutive commits folded into one
/// group: a tool call's release and write, or a pipeline run's pages. A commit that shares an
/// undo step with the commit before it is folded into that commit's group too: one that joins
/// its step, such as the stale-lines check after a hand edit, or one that takes it in, such
/// as a window Write taking in its release of typed lines. A group stays one unbroken range
/// of revisions, so reading its two edges gives its change.
fn groups(history: &[HistoryEntry], since: Revision) -> Vec<Fold<'_>> {
    let mut groups: Vec<Fold<'_>> = Vec::new();
    for entry in history {
        if entry.revision <= since || !matches!(entry.event, Event::Commit { .. }) {
            continue;
        }
        let joins = |last: &Fold<'_>| match &entry.event {
            Event::Commit {
                kind: Kind::Edit(Step::Join(joined)),
                ..
            } => last.commits.iter().any(|commit| commit.revision == *joined),
            Event::Commit {
                kind: Kind::Edit(Step::With(earlier)),
                ..
            } => earlier.contains(&last.revision()),
            _ => false,
        };
        if let Some(last) = groups.last_mut()
            && entry.revision.get() == last.revision().get() + 1
            && (joins(last)
                || last.cause().run.is_some()
                    && entry_cause(entry).is_some_and(|cause| cause.run == last.cause().run))
        {
            last.commits.push(entry);
        } else {
            groups.push(Fold {
                commits: vec![entry],
            });
        }
    }
    groups
}

fn entry_cause(entry: &HistoryEntry) -> Option<&Cause> {
    match &entry.event {
        Event::Commit { cause, .. } => Some(cause),
        Event::Note(_) => None,
    }
}

struct Fold<'history> {
    /// Commit entries only, in revision order with no gaps.
    commits: Vec<&'history HistoryEntry>,
}

impl Fold<'_> {
    fn cause(&self) -> &Cause {
        entry_cause(self.commits[0]).expect("a group holds commits")
    }

    fn from(&self) -> Revision {
        Revision::new(self.commits[0].revision.get() - 1)
    }

    fn revision(&self) -> Revision {
        self.commits[self.commits.len() - 1].revision
    }

    /// An agent's whole run is the agent's, whatever stages it ran; the user's is Koharu's when a
    /// Koharu stage wrote any of it.
    fn by(&self) -> By {
        match self.cause().actor {
            Actor::Agent { .. } => By::Agent,
            Actor::User
                if self.commits.iter().any(|entry| {
                    matches!(&entry.event, Event::Commit { producer: Some(producer), .. }
                        if producer.as_str().starts_with(KOHARU_STAGES))
                }) =>
            {
                By::Koharu
            }
            Actor::User => By::User,
        }
    }

    /// Gives each changed block its commit's reason, when the commits give more than one.
    fn block_reasons(&self, before: &Read, after: &Read, changes: &mut Changes) {
        let mut reasons = HashMap::<EntityId, &str>::new();
        let mut distinct = BTreeSet::new();
        for commit in &self.commits {
            let Event::Commit { cause, change, .. } = &commit.event else {
                continue;
            };
            let Some(reason) = cause.reason.as_deref() else {
                continue;
            };
            distinct.insert(reason);
            for component in &change.components {
                if let ComponentOwner::Entity(id) = component.owner {
                    reasons.insert(id, reason);
                }
            }
        }
        if distinct.len() < 2 {
            return;
        }
        for page in &mut changes.pages {
            for block in &mut page.blocks {
                // A text is its block's content entity's; tags and the like are too.
                let content = [&after.snapshot, &before.snapshot]
                    .iter()
                    .find_map(|snapshot| {
                        Some(snapshot.text_layer(block.id).ok()?.content().ok()?.id())
                    });
                block.reason = [Some(block.id), content]
                    .into_iter()
                    .flatten()
                    .find_map(|id| reasons.get(&id))
                    .map(|reason| (*reason).to_owned());
            }
        }
    }

    fn changes(&self) -> Vec<&Change> {
        self.commits
            .iter()
            .filter_map(|entry| match &entry.event {
                Event::Commit { change, .. } => Some(change),
                Event::Note(_) => None,
            })
            .collect()
    }

    fn entry(
        &self,
        outcomes: &HashMap<RunId, (Outcome, Option<String>)>,
        changes: Changes,
    ) -> Entry {
        let cause = self.cause();
        let (outcome, error) = cause
            .run
            .and_then(|run| outcomes.get(&run).cloned())
            .map_or((None, None), |(outcome, error)| (Some(outcome), error));
        let mut entry = Entry {
            revision: self.revision(),
            from: self.from(),
            commits: self.commits.len(),
            time: time(self.commits[self.commits.len() - 1].time),
            actor: self.by(),
            client: match &cause.actor {
                Actor::Agent { client } => Some(client.clone()),
                Actor::User => None,
            },
            action: cause.action.clone(),
            reason: cause.reason.clone(),
            outcome,
            error,
            undoes: Vec::new(),
            redoes: Vec::new(),
            restores_to: None,
            changes,
        };
        for commit in &self.commits {
            let Event::Commit { kind, .. } = &commit.event else {
                continue;
            };
            match kind {
                Kind::Edit(_) => {}
                Kind::Undo(revisions) | Kind::Rollback(revisions) | Kind::Revert(revisions) => {
                    entry.undoes.extend(revisions);
                }
                Kind::Redo(revisions) => entry.redoes.extend(revisions),
                Kind::Restore(revision) => entry.restores_to = Some(*revision),
            }
        }
        entry
    }
}

fn time(millis: u64) -> String {
    i64::try_from(millis)
        .ok()
        .and_then(DateTime::from_timestamp_millis)
        .map_or_else(String::new, |time| {
            time.with_timezone(&Local)
                .to_rfc3339_opts(SecondsFormat::Secs, false)
        })
}

/// The chapter read at one revision.
struct Read {
    snapshot: Snapshot,
    pages: Vec<ReadPage>,
}

impl Read {
    fn new(snapshot: Snapshot) -> Result<Self> {
        let pages = agent::read(&snapshot, &[])?;
        Ok(Self { snapshot, pages })
    }

    fn page(&self, page: EntityId) -> Option<&ReadPage> {
        self.pages.iter().find(|read| read.page == page)
    }
}

/// What changed from `before` to `after`: each block's fields, compared in the two reads, and a
/// count of everything else `commits` touched. A count names what an operation touched, so
/// something changed and changed back within the range still counts; a block field is compared
/// by value and doesn't. Relations aren't counted: the ones a block reads (its region) come and
/// go with its blocks and fields.
fn changes(before: &Read, after: &Read, commits: &[&Change]) -> Result<Changes> {
    let mut pages = BTreeMap::<EntityId, PageChanges>::new();
    let mut order = after
        .pages
        .iter()
        .chain(&before.pages)
        .map(|page| page.page)
        .collect::<Vec<_>>();
    let mut seen = BTreeSet::new();
    order.retain(|page| seen.insert(*page));

    for page in &order {
        let (old, new) = (before.page(*page), after.page(*page));
        let label = new
            .or(old)
            .map(|read| read.label.clone())
            .unwrap_or_default();
        let mut changes = PageChanges {
            page: *page,
            label,
            blocks: Vec::new(),
            counts: BTreeMap::new(),
            order: Vec::new(),
        };
        let old_lines = old.map_or(&[][..], |read| &read.lines[..]);
        let new_lines = new.map_or(&[][..], |read| &read.lines[..]);
        for line in new_lines {
            match old_lines.iter().find(|old| old.id == line.id) {
                Some(old) => compare(Some(old), Some(line), &mut changes.blocks)?,
                None => {
                    count(&mut changes.counts, "blocks added");
                    compare(None, Some(line), &mut changes.blocks)?;
                }
            }
        }
        for line in old_lines {
            if !new_lines.iter().any(|new| new.id == line.id) {
                count(&mut changes.counts, "blocks removed");
                compare(Some(line), None, &mut changes.blocks)?;
            }
        }
        let order = new_lines
            .iter()
            .filter_map(|new| old_lines.iter().find(|old| old.id == new.id))
            .map(|old| old.number)
            .collect::<Vec<_>>();
        if !order.is_sorted() {
            count(&mut changes.counts, "reading order");
            changes.order = order;
        }
        pages.insert(*page, changes);
    }

    let mut touched = BTreeSet::<(EntityId, &'static str, EntityId)>::new();
    let mut project = BTreeSet::new();
    // An entity added or removed counts once, as a whole, not again for each of its components.
    let mut whole_entities = BTreeSet::new();
    for change in commits {
        for entity in &change.entities {
            let (id, inserted) = match entity {
                EntityChange::Inserted(id) => (*id, true),
                EntityChange::Removed(id) => (*id, false),
            };
            whole_entities.insert(id);
            if let Some((page, what)) = whole(before, after, id, inserted)? {
                touched.insert((page, what, id));
            }
        }
    }
    for change in commits {
        for component in &change.components {
            match component.owner {
                ComponentOwner::Project => {
                    project.insert(component.kind.clone());
                }
                ComponentOwner::Entity(id) if whole_entities.contains(&id) => {}
                ComponentOwner::Entity(id) => {
                    if let Some((page, what)) = part(before, after, id, &component.kind)? {
                        touched.insert((page, what, id));
                    }
                }
                ComponentOwner::Relation(_) => {}
            }
        }
    }
    for (page, what, _) in touched {
        if let Some(changes) = pages.get_mut(&page) {
            count(&mut changes.counts, what);
        }
    }

    Ok(Changes {
        pages: order
            .iter()
            .filter_map(|page| pages.remove(page))
            .filter(|page| !page.blocks.is_empty() || !page.counts.is_empty())
            .collect(),
        project: project.into_iter().collect(),
    })
}

/// Each field of a block that differs from `before` to `after`. A block added or removed shows
/// only its texts.
fn compare(
    before: Option<&ReadLine>,
    after: Option<&ReadLine>,
    blocks: &mut Vec<BlockChange>,
) -> Result<()> {
    let line = after.or(before).expect("a block on one side");
    let (old, new) = (fields(before)?, fields(after)?);
    for field in FIELDS {
        let (old, new) = (&old[field], &new[field]);
        if old == new {
            continue;
        }
        let text = matches!(field, "japanese" | "english");
        if (before.is_none() || after.is_none()) && !text {
            continue;
        }
        if text && is_blank(old) && is_blank(new) {
            continue;
        }
        blocks.push(BlockChange {
            block: line.number,
            id: line.id,
            field,
            before: old.clone(),
            after: new.clone(),
            by: after.filter(|_| text).and_then(|line| match field {
                "japanese" => line.japanese_by.clone(),
                _ => line.english_by.clone(),
            }),
            reason: None,
        });
    }
    Ok(())
}

/// A block's fields as `read_chapter` shows them; a block that isn't there has null for every
/// field.
fn fields(line: Option<&ReadLine>) -> Result<BTreeMap<&'static str, FieldValue>> {
    FIELDS
        .into_iter()
        .map(|field| {
            let value = match (line, field) {
                (None, _) => FieldValue::Text(None),
                (Some(line), "japanese") => FieldValue::Text(Some(line.japanese.clone())),
                (Some(line), "english") => FieldValue::Text(line.english.clone()),
                (Some(line), "type") => FieldValue::Text(Some(line.kind.to_owned())),
                (Some(line), "speaker") => FieldValue::Text(line.speaker.clone()),
                (Some(line), "spoken_to") => FieldValue::Names(line.spoken_to.clone()),
                (Some(line), "talked_about") => FieldValue::Names(line.talked_about.clone()),
                (Some(line), "reviewed") => FieldValue::Flag(line.reviewed),
                (Some(line), "no_translate") => FieldValue::Flag(line.no_translate),
                // Each flag as its check and note, such as `agent: misread kanji`.
                (Some(line), "flagged") => FieldValue::Names(
                    line.flagged
                        .iter()
                        .map(|flag| format!("{}: {}", flag.check.name(), flag.note))
                        .collect(),
                ),
                (Some(_), field) => bail!("no block field {field}"),
            };
            Ok((field, value))
        })
        .collect()
}

fn is_blank(value: &FieldValue) -> bool {
    match value {
        FieldValue::Text(text) => text.as_deref().is_none_or(str::is_empty),
        FieldValue::Flag(_) | FieldValue::Names(_) => false,
    }
}

/// An entity added or removed, counted by what it is. Text layers and their parts are blocks,
/// counted by the block comparison.
fn whole(
    before: &Read,
    after: &Read,
    id: EntityId,
    inserted: bool,
) -> Result<Option<(EntityId, &'static str)>> {
    let snapshot = if inserted {
        &after.snapshot
    } else {
        &before.snapshot
    };
    let Some(page) = page_of(snapshot, id)? else {
        return Ok(None);
    };
    if page == id {
        return Ok(Some((
            page,
            if inserted {
                "page added"
            } else {
                "page removed"
            },
        )));
    }
    Ok(layer(snapshot, id)?
        .or(region(snapshot, id)?)
        .map(|what| (page, what)))
}

/// An entity's component that changed, counted by what it is. Block texts and tags are compared
/// field by field, and a block's structure comes and goes with the block.
fn part(
    before: &Read,
    after: &Read,
    id: EntityId,
    kind: &str,
) -> Result<Option<(EntityId, &'static str)>> {
    let snapshot = if after.snapshot.entity(id).is_ok() {
        &after.snapshot
    } else {
        &before.snapshot
    };
    let Some(page) = page_of(snapshot, id)? else {
        return Ok(None);
    };
    // The scene keeps its asset map private; its kind is part of the checkpoint format.
    const ASSETS: &str = "dev.koharu.assets";
    let what = match kind {
        <SourceText as Component>::KIND
        | <Translation as Component>::KIND
        | <TextRole as Component>::KIND
        | <TextContent as Component>::KIND
        | <TextLayout as Component>::KIND
        | <Group as Component>::KIND
        | <TextGroup as Component>::KIND
        | <EntityOrigin as Component>::KIND
        | <Tags as Component>::KIND
        | <LineFlags as Component>::KIND
        | <LineAnswers as Component>::KIND => None,
        <RasterLayer as Component>::KIND | ASSETS if page != id => layer(snapshot, id)?,
        ASSETS => Some("page images"),
        <Page as Component>::KIND => Some("page"),
        <DetectionAnalysis as Component>::KIND | <Region as Component>::KIND => {
            Some("detect regions")
        }
        <OcrAnalysis as Component>::KIND => Some("ocr"),
        <Typography as Component>::KIND => Some("typography"),
        <Geometry as Component>::KIND => Some("geometry"),
        <Visibility as Component>::KIND => Some("visibility"),
        _ => Some("other"),
    };
    Ok(what.map(|what| (page, what)))
}

fn layer(snapshot: &Snapshot, id: EntityId) -> Result<Option<&'static str>> {
    Ok(snapshot
        .component::<RasterLayer>(id)?
        .map(|layer| match layer.kind {
            RasterLayerKind::Cleanup => "inpaint",
            RasterLayerKind::Paint => "brush",
        }))
}

fn region(snapshot: &Snapshot, id: EntityId) -> Result<Option<&'static str>> {
    Ok((snapshot.component::<Region>(id)?.is_some()
        || snapshot.component::<DetectionAnalysis>(id)?.is_some())
    .then_some("detect regions"))
}

/// The page holding `id`, or None when `snapshot` doesn't have it.
fn page_of(snapshot: &Snapshot, id: EntityId) -> Result<Option<EntityId>> {
    if snapshot.entity(id).is_err() {
        return Ok(None);
    }
    let mut at = id;
    while let Some(parent) = snapshot.parent(at)? {
        at = parent;
    }
    Ok(snapshot.page(at).is_ok().then_some(at))
}

fn count(counts: &mut BTreeMap<String, usize>, what: &str) {
    *counts.entry(what.to_owned()).or_insert(0) += 1;
}

/// Keeps an entry's first [`ENTRY_BLOCKS`] block changes, in page and block order, and counts
/// the rest on their pages, so a run over a chapter stays a short entry.
fn cap(pages: &mut [PageChanges]) {
    let mut listed = 0;
    for page in pages {
        let keep = ENTRY_BLOCKS.saturating_sub(listed).min(page.blocks.len());
        listed += keep;
        for change in page.blocks.split_off(keep) {
            count(&mut page.counts, &format!("{} changes", change.field));
        }
    }
}

#[cfg(test)]
mod tests {
    use koharu_scene::{
        At, Authored, Generation, Origin, PageDraft, Patch, ProducerId, Step, TextLayoutKind,
    };

    use super::*;
    use crate::{
        add_block::Author,
        lines::{self, Field, LineEdit},
    };

    const CLIENT: &str = "claude-code";

    fn agent_cause(action: &str, run: RunId) -> Cause {
        Cause::new(
            Actor::Agent {
                client: CLIENT.to_owned(),
            },
            action,
        )
        .with_reason(Some("smoother".to_owned()))
        .in_run(run)
    }

    /// One page of blocks with OCR's Japanese, in two commits: the user's page, then OCR's read.
    async fn chapter(session: &mut Session, sources: &[&str]) -> Vec<EntityId> {
        let mut layers = Vec::new();
        let patch = session
            .snapshot()
            .patch(|edit| {
                let page = edit.add_page(PageDraft::new("p001", 800.0, 1200.0), At::End)?;
                for index in 0..sources.len() {
                    let content = edit.add_text_content(page, At::End)?;
                    let layer = edit.add_text_layer(
                        page,
                        At::End,
                        content,
                        &TextLayout {
                            origin: Origin::User,
                            kind: TextLayoutKind::Paragraph,
                            angle_degrees: None,
                        },
                    )?;
                    edit.set(
                        layer,
                        &Geometry::rectangle(50.0, 100.0 * index as f64 + 50.0, 200.0, 80.0),
                    )?;
                    layers.push((layer, content));
                }
                Ok(())
            })
            .unwrap();
        session
            .commit(patch, &Cause::user("Add page"), Step::Own)
            .await
            .unwrap();
        let ocr = Generation::new(ProducerId::new("dev.koharu.pipeline.ocr").unwrap());
        let mut edit = session.snapshot().edit_as(ocr.clone());
        for ((_, content), source) in layers.iter().zip(sources) {
            edit.set(
                *content,
                &SourceText {
                    text: Authored::generated((*source).to_owned(), ocr.clone()),
                    language: None,
                },
            )
            .unwrap();
        }
        session
            .commit(edit.finish().unwrap(), &Cause::user("Run OCR"), Step::Own)
            .await
            .unwrap();
        layers.into_iter().map(|(layer, _)| layer).collect()
    }

    fn english(layer: EntityId, text: &str) -> LineEdit {
        LineEdit {
            layer,
            field: Field::English,
            text: text.to_owned(),
        }
    }

    /// `edit` written as the agent, once what another author held is released.
    fn agent_write(snapshot: &Snapshot, edit: &LineEdit) -> Patch {
        let changes = lines::changes(snapshot, std::slice::from_ref(edit)).unwrap();
        lines::write(
            snapshot,
            &changes,
            &Author::Agent(agent::generation().unwrap()),
        )
        .unwrap()
    }

    /// The agent's English for `layer`, as the MCP edit tools write it: a release of another
    /// author's text, then the write, in one call's run.
    async fn agent_english(session: &mut Session, layer: EntityId, text: &str, run: RunId) {
        let cause = agent_cause("set_lines", run);
        let edit = english(layer, text);
        let release = lines::release(&session.snapshot(), &edit).unwrap();
        let mut with = Vec::new();
        if !release.patch.is_empty() {
            let commit = session.commit(release.patch, &cause, Step::Off).await;
            with.push(commit.unwrap().revision);
        }
        let patch = agent_write(&session.snapshot(), &edit);
        session
            .commit(patch, &cause, Step::With(with))
            .await
            .unwrap();
    }

    async fn user_english(session: &mut Session, layer: EntityId, text: &str) {
        let snapshot = session.snapshot();
        let content = snapshot.text_layer(layer).unwrap().content().unwrap().id();
        let patch = snapshot
            .patch(|edit| {
                edit.set(
                    content,
                    &Translation {
                        text: Authored::user(text.to_owned()),
                        language: None,
                    },
                )
            })
            .unwrap();
        session
            .commit(patch, &Cause::user("Edit translation"), Step::Own)
            .await
            .unwrap();
    }

    const NONE: FieldValue = FieldValue::Text(None);

    fn text(text: &str) -> FieldValue {
        FieldValue::Text(Some(text.to_owned()))
    }

    fn texts(entry: &Entry) -> Vec<(usize, &str, FieldValue, FieldValue)> {
        entry
            .changes
            .pages
            .iter()
            .flat_map(|page| &page.blocks)
            .map(|block| {
                (
                    block.block,
                    block.field,
                    block.before.clone(),
                    block.after.clone(),
                )
            })
            .collect()
    }

    #[tokio::test]
    async fn a_new_reading_order_gives_the_numbers_from_before() {
        let mut session = Session::memory().await.unwrap();
        let layers = chapter(&mut session, &["一", "二", "三"]).await;
        let snapshot = session.snapshot();
        let page = snapshot.pages().next().unwrap().id();
        let order = [layers[2], layers[0], layers[1]];
        let patch = agent::reading_order(&snapshot, page, &order).unwrap();
        session
            .commit(patch, &Cause::user("Reorder"), Step::Own)
            .await
            .unwrap();
        let entry = &history(&session, None, 1, None).unwrap().entries[0];
        let page = &entry.changes.pages[0];
        assert_eq!(page.order, [3, 1, 2]);
        assert_eq!(page.counts["reading order"], 1);
    }

    #[tokio::test]
    async fn a_call_that_gives_each_line_its_reason_shows_each_on_its_block() {
        let mut session = Session::memory().await.unwrap();
        let layers = chapter(&mut session, &["一", "二", "三"]).await;
        let run = RunId::new();
        // As `set_lines` writes: a commit per line, each with its reason, in the call's one run.
        for (layer, why) in [(layers[0], "first"), (layers[2], "third")] {
            let cause = agent_cause("set_lines", run).with_reason(Some(why.to_owned()));
            let patch = agent_write(&session.snapshot(), &english(layer, why));
            session.commit(patch, &cause, Step::Own).await.unwrap();
        }
        let entry = &history(&session, None, 1, None).unwrap().entries[0];
        assert_eq!(entry.commits, 2);
        let reasons = entry
            .changes
            .pages
            .iter()
            .flat_map(|page| &page.blocks)
            .map(|block| (block.block, block.reason.as_deref()))
            .collect::<Vec<_>>();
        assert_eq!(reasons, [(1, Some("first")), (3, Some("third"))]);

        // One reason for the call: the entry's alone.
        agent_english(&mut session, layers[1], "Two", RunId::new()).await;
        let entry = &history(&session, None, 1, None).unwrap().entries[0];
        assert_eq!(entry.reason.as_deref(), Some("smoother"));
        assert!(
            entry.changes.pages[0]
                .blocks
                .iter()
                .all(|block| block.reason.is_none())
        );
    }

    #[tokio::test]
    async fn lists_the_agents_and_users_changes_and_their_undo_newest_first() {
        let mut session = Session::memory().await.unwrap();
        let layers = chapter(&mut session, &["一", "二", "三"]).await;
        let run = RunId::new();
        agent_english(&mut session, layers[0], "One", run).await;
        session
            .note(Note::RunEnded {
                run,
                outcome: Outcome::Finished,
                error: None,
            })
            .await
            .unwrap();
        user_english(&mut session, layers[1], "Two").await;
        user_english(&mut session, layers[2], "Three").await;
        session.undo(&Cause::user("Undo")).await.unwrap();

        let history = history(&session, None, 30, None).unwrap();
        assert_eq!(history.head, Revision::new(6));
        assert_eq!(history.start, Revision::ZERO);
        let actions = history
            .entries
            .iter()
            .map(|entry| (entry.actor, entry.action.as_str(), entry.revision.get()))
            .collect::<Vec<_>>();
        assert_eq!(
            actions,
            [
                (By::User, "Undo", 6),
                (By::User, "Edit translation", 5),
                (By::User, "Edit translation", 4),
                (By::Agent, "set_lines", 3),
                (By::Koharu, "Run OCR", 2),
                (By::User, "Add page", 1),
            ]
        );

        let [undo, third, second, agent, ocr, page] = &history.entries[..] else {
            unreachable!()
        };
        assert_eq!(undo.undoes, [Revision::new(5)]);
        assert_eq!(texts(undo), [(3, "english", text("Three"), NONE)]);
        assert_eq!(texts(third), [(3, "english", NONE, text("Three"))]);
        assert_eq!(texts(second), [(2, "english", NONE, text("Two"))]);
        assert_eq!(
            second.changes.pages[0].blocks[0].by.as_deref(),
            Some("user")
        );

        assert_eq!(agent.client.as_deref(), Some(CLIENT));
        assert_eq!(agent.reason.as_deref(), Some("smoother"));
        assert_eq!(agent.outcome, Some(Outcome::Finished));
        assert_eq!(texts(agent), [(1, "english", NONE, text("One"))]);
        assert_eq!(
            agent.changes.pages[0].blocks[0].by.as_deref(),
            Some("agent")
        );
        assert_eq!(agent.changes.pages[0].label, "p001");

        assert_eq!(texts(ocr).len(), 3);
        assert_eq!(texts(page), []);
        assert_eq!(page.changes.pages[0].counts["blocks added"], 3);
        assert_eq!(page.changes.pages[0].counts["page added"], 1);
        assert_eq!(page.changes.pages[0].counts.len(), 2);

        let agent_only = super::history(&session, None, 30, Some(Who::Agent)).unwrap();
        assert_eq!(agent_only.entries.len(), 1);
        assert_eq!(agent_only.entries[0].revision, Revision::new(3));

        let newest = super::history(&session, Some(Revision::new(3)), 2, None).unwrap();
        assert_eq!(
            newest
                .entries
                .iter()
                .map(|entry| entry.revision.get())
                .collect::<Vec<_>>(),
            [6, 5]
        );
        assert!(newest.more);
    }

    #[tokio::test]
    async fn folds_a_calls_release_and_write_and_shows_a_stopped_run() {
        let mut session = Session::memory().await.unwrap();
        let layers = chapter(&mut session, &["一"]).await;
        user_english(&mut session, layers[0], "The user's").await;
        let run = RunId::new();
        agent_english(&mut session, layers[0], "Agent's", run).await;
        session
            .note(Note::RunEnded {
                run,
                outcome: Outcome::Stopped,
                error: None,
            })
            .await
            .unwrap();

        let history = history(&session, None, 30, None).unwrap();
        let agent = &history.entries[0];
        assert_eq!(agent.commits, 2);
        assert_eq!((agent.from.get(), agent.revision.get()), (3, 5));
        assert_eq!(agent.outcome, Some(Outcome::Stopped));
        assert_eq!(
            texts(agent),
            [(1, "english", text("The user's"), text("Agent's"))]
        );
    }

    #[tokio::test]
    async fn a_commit_joining_an_edits_undo_step_is_one_entry_with_it() {
        let mut session = Session::memory().await.unwrap();
        let layers = chapter(&mut session, &["一", "二"]).await;
        user_english(&mut session, layers[0], "One").await;
        let edit = session.snapshot().revision();
        // As the stale-lines check after a hand edit: a flag, joined to the edit's step.
        let flag = crate::flags::raise(
            &session.snapshot(),
            layers[0],
            crate::flags::Check::Agent,
            "a note",
        )
        .unwrap();
        session
            .commit(flag, &Cause::user("Edit translation"), Step::Join(edit))
            .await
            .unwrap();
        user_english(&mut session, layers[1], "Two").await;

        let history = history(&session, None, 30, None).unwrap();
        let revisions = history
            .entries
            .iter()
            .map(|entry| (entry.from.get(), entry.revision.get(), entry.commits))
            .collect::<Vec<_>>();
        assert_eq!(revisions, [(4, 5, 1), (2, 4, 2), (1, 2, 1), (0, 1, 1)]);
        let fields = texts(&history.entries[1])
            .into_iter()
            .map(|(block, field, _, _)| (block, field))
            .collect::<Vec<_>>();
        assert_eq!(fields, [(1, "english"), (1, "flagged")]);
    }

    #[tokio::test]
    async fn a_write_taking_in_its_release_of_typed_lines_is_one_entry_with_it() {
        let mut session = Session::memory().await.unwrap();
        let layers = chapter(&mut session, &["一"]).await;
        user_english(&mut session, layers[0], "The user's").await;
        // As a window Write over a typed line: no run, a release, a write that takes it in,
        // and the stale-lines check joined to the write.
        let cause = Cause::user("Write r1");
        let edit = english(layers[0], "Run's");
        let release = lines::release(&session.snapshot(), &edit).unwrap();
        let release = session
            .commit(release.patch, &cause, Step::Off)
            .await
            .unwrap()
            .revision;
        let patch = agent_write(&session.snapshot(), &edit);
        let write = session
            .commit(patch, &cause, Step::With(vec![release]))
            .await
            .unwrap()
            .revision;
        let flag = crate::flags::raise(
            &session.snapshot(),
            layers[0],
            crate::flags::Check::Agent,
            "a note",
        )
        .unwrap();
        session
            .commit(flag, &cause, Step::Join(write))
            .await
            .unwrap();

        let history = history(&session, None, 30, None).unwrap();
        let write = &history.entries[0];
        assert_eq!(
            (write.from.get(), write.revision.get(), write.commits),
            (3, 6, 3)
        );
        assert_eq!(write.action, "Write r1");
        assert_eq!(history.entries[1].action, "Edit translation");
        let english = texts(write)
            .into_iter()
            .filter(|(_, field, _, _)| *field == "english")
            .map(|(_, _, before, after)| (before, after))
            .collect::<Vec<_>>();
        assert_eq!(english, [(text("The user's"), text("Run's"))]);
    }

    #[tokio::test]
    async fn changes_since_gives_each_blocks_net_change() {
        let mut session = Session::memory().await.unwrap();
        let layers = chapter(&mut session, &["一", "二"]).await;
        agent_english(&mut session, layers[0], "One", RunId::new()).await;
        agent_english(&mut session, layers[1], "Two", RunId::new()).await;
        let visit = session.snapshot().revision();
        user_english(&mut session, layers[0], "First").await;
        user_english(&mut session, layers[0], "Uno").await;
        user_english(&mut session, layers[1], "Dos").await;
        user_english(&mut session, layers[1], "Two").await;

        let since = changes_since(&session, visit).unwrap();
        assert_eq!((since.from, since.head), (visit.get(), visit.get() + 4));
        assert_eq!(since.entries, BTreeMap::from([(By::User, 4)]));
        let blocks = &since.changes.pages[0].blocks;
        assert_eq!(blocks.len(), 1);
        assert_eq!(
            (
                blocks[0].block,
                blocks[0].field,
                &blocks[0].before,
                &blocks[0].after
            ),
            (1, "english", &text("One"), &text("Uno"))
        );
        assert_eq!(blocks[0].by.as_deref(), Some("user"));

        assert!(changes_since(&session, Revision::new(visit.get() + 5)).is_err());
    }

    #[tokio::test]
    async fn an_entry_lists_its_first_block_changes_and_counts_the_rest() {
        let mut session = Session::memory().await.unwrap();
        let sources = (0..ENTRY_BLOCKS + 3)
            .map(|index| format!("文{index}"))
            .collect::<Vec<_>>();
        let sources = sources.iter().map(String::as_str).collect::<Vec<_>>();
        chapter(&mut session, &sources).await;

        let history = history(&session, None, 1, None).unwrap();
        let page = &history.entries[0].changes.pages[0];
        assert_eq!(page.blocks.len(), ENTRY_BLOCKS);
        assert_eq!(page.counts["japanese changes"], 3);

        let whole = entry(&session, history.entries[0].revision).unwrap();
        assert_eq!(whole.changes.pages[0].blocks.len(), ENTRY_BLOCKS + 3);
        assert!(
            !whole.changes.pages[0]
                .counts
                .contains_key("japanese changes")
        );
        assert!(entry(&session, Revision::new(9)).is_err());
    }

    #[tokio::test]
    async fn reverting_a_calls_commits_together_brings_back_the_text_before_it() {
        let mut session = Session::memory().await.unwrap();
        let layers = chapter(&mut session, &["一", "二"]).await;
        user_english(&mut session, layers[0], "The user's").await;
        agent_english(&mut session, layers[0], "Agent's", RunId::new()).await;
        let call = history(&session, None, 1, None).unwrap().entries[0].revision;
        let commits = commits(&session, call).unwrap();
        assert_eq!(commits.len(), 2);

        session
            .revert(commits, &Cause::user("Undo just this"))
            .await
            .unwrap();
        let reverted = &history(&session, None, 1, None).unwrap().entries[0];
        assert_eq!(
            reverted.undoes,
            [call.get() - 1, call.get()].map(Revision::new)
        );
        assert_eq!(
            texts(reverted),
            [(1, "english", text("Agent's"), text("The user's"))]
        );
    }

    #[tokio::test]
    async fn changed_since_names_the_blocks_a_later_edit_changed_again() {
        let mut session = Session::memory().await.unwrap();
        let layers = chapter(&mut session, &["一", "二"]).await;
        agent_english(&mut session, layers[0], "One", RunId::new()).await;
        agent_english(&mut session, layers[1], "Two", RunId::new()).await;
        let first = history(&session, None, 2, None).unwrap().entries[1].revision;
        user_english(&mut session, layers[0], "Uno").await;
        user_english(&mut session, layers[1], "Dos").await;

        let revisions = commits(&session, first).unwrap();
        assert!(matches!(
            session
                .revert(revisions, &Cause::user("Undo just this"))
                .await,
            Err(koharu_scene::Error::PatchConflict(_))
        ));
        let since = changed_since(&session, first).unwrap();
        assert_eq!(since.pages.len(), 1);
        let blocks = &since.pages[0].blocks;
        assert_eq!(
            blocks
                .iter()
                .map(|block| (block.block, block.field, &block.after))
                .collect::<Vec<_>>(),
            [(1, "english", &text("Uno"))]
        );
    }

    #[tokio::test]
    async fn a_flag_shows_as_a_field_change_with_its_check_and_note() {
        let mut session = Session::memory().await.unwrap();
        let layers = chapter(&mut session, &["一"]).await;
        let patch = crate::flags::raise(
            &session.snapshot(),
            layers[0],
            crate::flags::Check::Agent,
            "kanji unclear",
        )
        .unwrap();
        session
            .commit(patch, &agent_cause("flag_lines", RunId::new()), Step::Own)
            .await
            .unwrap();
        let listed = history(&session, None, 1, None).unwrap();
        let entry = &listed.entries[0];
        assert!(entry.changes.pages[0].counts.is_empty());
        assert_eq!(
            texts(entry),
            [(
                1,
                "flagged",
                FieldValue::Names(Vec::new()),
                FieldValue::Names(vec!["agent: kanji unclear".to_owned()])
            )]
        );
    }
}
