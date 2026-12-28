import { call } from '@/lib/backend'
import type { Category, Character, Gender, Series, Term } from '@koharu/bridge/protocol'
import { commands } from '@koharu/bridge/protocol'

import { optional, slug, splitList } from './format'

// Rows hold lists as typed, so a comma can be typed before the next name.
export type CharacterRow = {
  key: number
  id: string
  names: string
  reading: string
  gender: Gender
  english: string
  note: string
  alwaysSend: boolean
}
export type TermRow = Omit<CharacterRow, 'names' | 'reading' | 'gender'> & {
  forms: string
  category: Category | null
}

let nextKey = 0
const join = (items: string[] | undefined) => (items ?? []).join(', ')

export function characterRow(character?: Character): CharacterRow {
  return {
    key: nextKey++,
    id: character?.id ?? '',
    names: join(character?.names_ja),
    reading: character?.reading ?? '',
    gender: character?.gender ?? 'unknown',
    english: character?.english ?? '',
    note: character?.note ?? '',
    alwaysSend: character?.always_send ?? false,
  }
}

export function termRow(term?: Term): TermRow {
  return {
    key: nextKey++,
    id: term?.id ?? '',
    forms: join(term?.source_ja),
    english: term?.english ?? '',
    note: term?.note ?? '',
    alwaysSend: term?.always_send ?? false,
    category: term?.category ?? null,
  }
}

// An entry left without an ID takes one from its English, as a new series takes one from its title.
export const entryId = (row: { id: string; english: string }) => row.id.trim() || slug(row.english)

function toCharacter(row: CharacterRow): Character {
  return {
    id: entryId(row),
    names_ja: splitList(row.names),
    reading: optional(row.reading),
    gender: row.gender,
    english: optional(row.english),
    note: optional(row.note),
    always_send: row.alwaysSend,
  }
}

function toTerm(row: TermRow): Term {
  return {
    id: entryId(row),
    source_ja: splitList(row.forms),
    english: optional(row.english),
    note: optional(row.note),
    always_send: row.alwaysSend,
    category: row.category,
  }
}

/** How a search compares text: whatever its case, its width (ＡＢＣ, ｶﾅ) or its accents, so `flugel`
 * finds Flügel. Only Latin accents: か and が stay apart. */
const folded = (text: string) =>
  text
    .normalize('NFKD')
    .replace(/[\u0300-\u036f]/g, '')
    .normalize('NFC')
    .toLowerCase()
    .trim()

/** Whether a search of Characters & Terms finds a row: by its ID, its Japanese or its English. */
export function found(query: string, row: CharacterRow | TermRow): boolean {
  const needle = folded(query)
  if (!needle) return true
  const japanese = 'names' in row ? [row.names, row.reading] : [row.forms]
  return [entryId(row), ...japanese, row.english].some((text) => folded(text).includes(needle))
}

export type CastRows = { characters: CharacterRow[]; terms: TermRow[] }

/** Unsaved rows, with the saved ones the edits started from: a row and the saved one it came from
 * share a key, whatever became of its ID. */
export type CastDraft = CastRows & { base: CastRows }

export function castRows(series: Series): CastRows {
  return {
    characters: (series.characters ?? []).map(characterRow),
    terms: (series.terms ?? []).map(termRow),
  }
}

/** `mine` with `now`'s value in every field the user hasn't changed since `base`. */
function mergeRow<Row extends CharacterRow | TermRow>(base: Row, mine: Row, now: Row): Row {
  const merged = { ...now, key: mine.key }
  for (const field of Object.keys(now) as (keyof Row)[]) {
    if (field !== 'key' && mine[field] !== base[field]) merged[field] = mine[field]
  }
  return merged
}

function mergeRows<Row extends CharacterRow | TermRow>(
  base: Row[],
  mine: Row[],
  now: Row[],
  blank: Row,
): { base: Row[]; rows: Row[] } {
  const left = new Map(mine.map((row) => [row.key, row]))
  const known = new Map(base.map((row) => [row.id, row]))
  const baseKeys = new Set(base.map((row) => row.key))
  const nextBase: Row[] = []
  const rows: Row[] = []
  for (const row of now) {
    const from = known.get(row.id)
    // One the user added too, with the same ID, becomes one entry with it.
    const own = from
      ? left.get(from.key)
      : mine.find((other) => !baseKeys.has(other.key) && entryId(other) === row.id)
    const key = from?.key ?? own?.key ?? row.key
    nextBase.push({ ...row, key })
    if (own) {
      left.delete(own.key)
      rows.push(mergeRow(from ?? blank, own, row))
    } else if (!from) {
      rows.push(row)
    }
    // Otherwise the user deleted it, and it stays deleted.
  }
  // The user's new rows, and the ones deleted elsewhere that they had changed.
  const edited = (row: Row) => {
    const from = base.find((other) => other.key === row.key)
    return !from || (Object.keys(row) as (keyof Row)[]).some((field) => row[field] !== from[field])
  }
  return { base: nextBase, rows: [...rows, ...[...left.values()].filter(edited)] }
}

const same = (a: CastRows, b: CastRows) =>
  JSON.stringify([a.characters.map(toCharacter), a.terms.map(toTerm)]) ===
  JSON.stringify([b.characters.map(toCharacter), b.terms.map(toTerm)])

/** The user's edits on the series as it's saved now, so a save keeps what an agent or the other
 * editor saved since they began. Where both changed a field, the user's stands. Undefined once
 * nothing is left unsaved. */
export function rebase(draft: CastDraft, series: Series): CastDraft | undefined {
  const now = castRows(series)
  const characters = mergeRows(
    draft.base.characters,
    draft.characters,
    now.characters,
    characterRow(),
  )
  const terms = mergeRows(draft.base.terms, draft.terms, now.terms, termRow())
  const next = {
    characters: characters.rows,
    terms: terms.rows,
    base: { characters: characters.base, terms: terms.base },
  }
  return same(next, next.base) ? undefined : next
}

/** Saves the draft on the series as it is on disk, read again here: with the editor off screen
 * nothing has brought the draft up to date. */
export async function saveCast(series: string, draft: CastDraft): Promise<void> {
  const cast = rebase(draft, await call(commands.readSeries, series))
  if (!cast) return
  await call(
    commands.saveSeriesCast,
    series,
    cast.characters.map(toCharacter),
    cast.terms.map(toTerm),
  )
}
