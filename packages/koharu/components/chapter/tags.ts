import type {
  Block,
  BlockType,
  Character,
  Check,
  Flag,
  TagEdit,
  Tags,
} from '@koharu/bridge/protocol'

/** The prototype's block types, with its label editor's colours. */
export const BLOCK_TYPES = [
  { type: 'dialogue', color: '#005aff' },
  { type: 'thought', color: '#9600dc' },
  { type: 'narration', color: '#00968c' },
  { type: 'sfx', color: '#e60000' },
  { type: 'background', color: '#965a00' },
  { type: 'offpanel', color: '#ff7800' },
  { type: 'not_text', color: '#828282' },
] as const satisfies readonly { type: BlockType; color: string }[]

export function typeColor(type: BlockType): string {
  return BLOCK_TYPES.find((entry) => entry.type === type)?.color ?? '#828282'
}

/** Speaker values that aren't character IDs, as in `series.json`. */
export const RESERVED_SPEAKERS = ['unknown', 'multiple'] as const

export type Filter = 'all' | 'unreviewed' | 'flagged'

export const FILTERS: { filter: Filter; label: string }[] = [
  { filter: 'all', label: 'All' },
  { filter: 'unreviewed', label: 'Unreviewed' },
  { filter: 'flagged', label: 'Flagged' },
]

export const FLAG_TEXT: Record<Flag, string> = {
  low_score: 'Detect was unsure (score below 0.4): often a sweat mark or a bit of art.',
  no_japanese:
    'Letters or digits but no Japanese: English already, so Translate off, or misread art.',
}

/** Who raised a line's flag (`cfmt::flags::Check`). */
export const CHECK_NAME: Record<Check, string> = {
  agent: 'Agent',
  stale: 'Stale',
  draft: 'Draft',
  empty: 'Empty',
  japanese: 'Japanese',
  glossary: 'Glossary',
  ellipsis: 'Ellipses',
  overflow: 'Overflow',
  reader: 'Reader',
}

/** Checks that own their flags (`Check::computed`), each with what makes a line pass: a flag goes
 * then, never by hand. */
export const COMPUTED: Partial<Record<Check, string>> = {
  stale:
    'its Japanese is put back, you type its English, or Write writes a run sent with this Japanese',
  draft: 'you type its English, or Write writes a run with English for it',
  empty: 'it has English, or Translate goes off',
  japanese: 'its English has no Japanese left',
  glossary: "its English has the glossary's English for each name and term in its Japanese",
  ellipsis: 'the chapter uses only one of ... and …',
  overflow: 'its English fits its box at a readable size',
}

/** Checks whose flag can be answered *Not a problem* (`Check::answerable`): those that judge
 * the line's words, so the answer holds until its Japanese or English changes. */
export const ANSWERABLE: ReadonlySet<Check> = new Set<Check>([
  'stale',
  'draft',
  'empty',
  'japanese',
  'glossary',
  'ellipsis',
])

/** What can flag a line, for the one list of problems: Koharu's doubts, or a check. */
export type FlagKind = 'doubt' | Check

export const FLAG_KINDS: { kind: FlagKind; label: string }[] = [
  { kind: 'doubt', label: 'Doubts' },
  ...(Object.keys(CHECK_NAME) as Check[]).map((check) => ({
    kind: check,
    label: CHECK_NAME[check],
  })),
]

/** What flags the block: Koharu's doubts while it's not yet reviewed, and each check's flags until
 * The user clears them or the line passes. */
export function flagKinds(block: Block): FlagKind[] {
  const kinds = new Set<FlagKind>(block.line_flags.map((flag) => flag.check))
  if (!block.tags.reviewed && block.flags.length > 0) kinds.add('doubt')
  return [...kinds]
}

/** Flagged as in the prototype's filter, by `kind`, or by anything with it null. */
export function flagged(block: Block, kind: FlagKind | null = null): boolean {
  const kinds = flagKinds(block)
  return kind === null ? kinds.length > 0 : kinds.includes(kind)
}

export function matches(block: Block, filter: Filter, kind: FlagKind | null = null): boolean {
  if (filter === 'unreviewed') return !block.tags.reviewed
  if (filter === 'flagged') return flagged(block, kind)
  return true
}

export function characterName(character: Character): string {
  return character.english?.trim() || character.id
}

/** As `cfmt::tags::Tags::apply`, so a change shows before Koharu confirms it. */
export function applyEdit(tags: Tags, edit: TagEdit): Tags {
  const toggle = (ids: string[], id: string, on: boolean) => {
    const trimmed = id.trim()
    const rest = ids.filter((listed) => listed !== trimmed)
    return on && trimmed ? [...rest, trimmed] : rest
  }
  if ('block_type' in edit && edit.block_type) return { ...tags, block_type: edit.block_type }
  if ('translate' in edit && edit.translate !== undefined)
    return { ...tags, translate: edit.translate }
  if ('speaker' in edit && edit.speaker !== undefined) {
    return { ...tags, speaker: edit.speaker?.trim() || null }
  }
  if ('addressee' in edit && edit.addressee) {
    return {
      ...tags,
      addressee: toggle(tags.addressee, edit.addressee.character, edit.addressee.on),
    }
  }
  if ('refers_to' in edit && edit.refers_to) {
    return {
      ...tags,
      refers_to: toggle(tags.refers_to, edit.refers_to.character, edit.refers_to.on),
    }
  }
  if ('reviewed' in edit && edit.reviewed !== undefined) return { ...tags, reviewed: edit.reviewed }
  return tags
}
