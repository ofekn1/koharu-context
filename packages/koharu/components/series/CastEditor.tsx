'use client'

import { FileDown, FileUp, Plus, Trash2 } from 'lucide-react'
import { useEffect, useMemo, useRef, useState } from 'react'

import { call } from '@/lib/backend'
import type {
  CastImport,
  Category,
  Character,
  Gender,
  SeriesOverview,
  Term,
} from '@koharu/bridge/protocol'
import { commands } from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import { toast } from '@koharu/ui/components/toast'
import { Tooltip, TooltipContent, TooltipTrigger } from '@koharu/ui/components/tooltip'

import { refreshSeries, useDraft } from './api'
import { CsvImportDialog } from './CsvImportDialog'
import { optional, slug, splitList } from './format'

const genders: Gender[] = ['unknown', 'male', 'female', 'nonbinary']

/** A term's categories, in the order the picker lists them. Send never gets them. */
const categories: [Category, string][] = [
  ['skill_or_spell', 'Skill or spell'],
  ['place', 'Place'],
  ['item', 'Item'],
  ['title_or_rank', 'Title or rank'],
  ['organization', 'Organization'],
  ['other', 'Other'],
]

// Rows hold lists as typed, so a comma can be typed before the next name.
type CharacterRow = {
  key: number
  id: string
  names: string
  reading: string
  gender: Gender
  english: string
  note: string
  alwaysSend: boolean
}
type TermRow = Omit<CharacterRow, 'names' | 'reading' | 'gender'> & {
  forms: string
  category: Category | null
}

/** How the terms table shows its rows: one category's only, and in what order. The saved
 * list keeps its own order. */
type TermFilter = Category | 'all' | 'none'
type TermSort = 'list' | 'id' | 'english' | 'category' | 'lines'

/** A new entry to open with its Japanese filled in, from the editor's selected block. */
export type Adding = { kind: 'character' | 'term'; japanese: string }

let nextKey = 0
const join = (items: string[] | undefined) => (items ?? []).join(', ')

function characterRow(character?: Character): CharacterRow {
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

function termRow(term?: Term): TermRow {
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
const entryId = (row: { id: string; english: string }) => row.id.trim() || slug(row.english)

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

const cell =
  'h-7 w-full min-w-0 rounded-md border border-transparent bg-transparent px-1.5 text-[11px] outline-none hover:border-border focus:border-ring focus:bg-background'
const pin = 'size-3.5 cursor-pointer align-middle accent-[var(--primary)]'

// What a header needs said, as a tooltip, so the editor is only its tables.
const tips: Record<string, string> = {
  ID: 'Made from the English when left empty.',
  'Japanese names': 'Separate with commas.',
  'Japanese forms': 'Separate with commas.',
  'Always send':
    'Sent with every chapter, not only where it comes up: a main character who’s only ever “I” or “he”, or a note that applies everywhere. The Send panel can change it for one Send.',
  'Comes up in':
    'Lines whose Japanese has a name or form, and lines whose tags name the character.',
  Category: 'For sorting and filtering here. Send never gets it.',
}

function Head({ label }: { label: string }) {
  const tip = tips[label]
  return (
    <th className='px-1.5 pb-1.5 text-left text-[10px] font-medium text-muted-foreground'>
      {tip ? (
        <Tooltip>
          <TooltipTrigger
            render={
              <span className='cursor-help underline decoration-muted-foreground/50 decoration-dotted underline-offset-2' />
            }
          >
            {label}
          </TooltipTrigger>
          <TooltipContent className='text-[11px] leading-4'>{tip}</TooltipContent>
        </Tooltip>
      ) : (
        label
      )}
    </th>
  )
}

type CastDraft = { characters: CharacterRow[]; terms: TermRow[] }

async function saveCast(series: string, cast: CastDraft): Promise<void> {
  await call(
    commands.saveSeriesCast,
    series,
    cast.characters.map(toCharacter),
    cast.terms.map(toTerm),
  )
}

/** Edits series.json's characters and terms, as the prototype's series tab does. The series home
 * shows it, with its draft kept under `draft` so leaving loses nothing, and the Chapter tab's
 * Glossary dialog, which can open it on a new entry (`adding`) and hears of a save (`onSaved`) and
 * of unsaved changes (`onDirty`). */
export function CastEditor({
  overview,
  draft: draftKey = null,
  adding,
  onSaved,
  onDirty,
}: {
  overview: SeriesOverview
  draft?: string | null
  adding?: Adding | null
  onSaved?: () => Promise<void>
  onDirty?: (dirty: boolean) => void
}) {
  const { series, appearances } = overview
  // The rows as saved, until an edit starts a draft; a refetch replaces only these.
  const saved = useMemo<CastDraft>(
    () => ({
      characters: (series.characters ?? []).map(characterRow),
      terms: (series.terms ?? []).map(termRow),
    }),
    [series],
  )
  const [draft, setDraft] = useDraft<CastDraft>(draftKey, {
    series: series.series,
    editor: 'Characters & Terms',
    save: async (cast) => {
      await saveCast(series.series, cast)
      await refreshSeries(series.series)
    },
  })
  // For the new entry's effect, which runs only on a new request: a save refetching `saved` must
  // not add the entry again.
  const latest = useRef(saved)
  latest.current = saved
  const { characters, terms } = draft ?? saved
  const dirty = draft !== undefined
  const [saving, setSaving] = useState(false)
  const [focusKey, setFocusKey] = useState<number | null>(null)
  const [termFilter, setTermFilter] = useState<TermFilter>('all')
  const [termSort, setTermSort] = useState<TermSort>('list')
  const [csv, setCsv] = useState<CastImport | null>(null)
  const change = (update: (cast: CastDraft) => CastDraft) =>
    setDraft((current) => update(current ?? saved))
  const setCharacters = (update: (rows: CharacterRow[]) => CharacterRow[]) =>
    change((cast) => ({ ...cast, characters: update(cast.characters) }))
  const setTerms = (update: (rows: TermRow[]) => TermRow[]) =>
    change((cast) => ({ ...cast, terms: update(cast.terms) }))

  useEffect(() => onDirty?.(dirty), [dirty, onDirty])

  // One row per request, made once, so adding it again (React runs effects twice in development)
  // finds it there.
  const added = useMemo(
    () =>
      adding?.kind === 'character'
        ? { character: { ...characterRow(), names: adding.japanese } }
        : adding?.kind === 'term'
          ? { term: { ...termRow(), forms: adding.japanese } }
          : null,
    [adding],
  )
  useEffect(() => {
    if (!added) return
    const missing =
      <Row extends { key: number }>(row: Row) =>
      (rows: Row[]) =>
        rows.some((other) => other.key === row.key) ? rows : [...rows, row]
    setDraft((current) => {
      const cast = current ?? latest.current
      return {
        characters: added.character ? missing(added.character)(cast.characters) : cast.characters,
        terms: added.term ? missing(added.term)(cast.terms) : cast.terms,
      }
    })
    setFocusKey((added.character ?? added.term)?.key ?? null)
  }, [added, setDraft])

  // The new entry's English, where typing starts.
  const focusEnglish = (key: number) => (input: HTMLInputElement | null) => {
    if (!input || key !== focusKey) return
    setFocusKey(null)
    input.scrollIntoView({ block: 'center' })
    input.focus()
  }

  // A term not saved yet always shows, so one just added isn't filtered out.
  const shownTerms = useMemo(() => {
    const lines = (row: TermRow) =>
      Object.values(appearances[row.id.trim()] ?? {}).reduce((sum, count) => sum + count, 0)
    const saved = new Set((series.terms ?? []).map((term) => term.id))
    const kept = terms.filter(
      (row) =>
        termFilter === 'all' ||
        !saved.has(entryId(row)) ||
        (termFilter === 'none' ? row.category === null : row.category === termFilter),
    )
    if (termSort === 'list') return kept
    const rank = (row: TermRow) => {
      const index = categories.findIndex(([value]) => value === row.category)
      return index < 0 ? categories.length : index
    }
    const by = (a: TermRow, b: TermRow) => {
      switch (termSort) {
        case 'id':
          return 0
        case 'english':
          return a.english.trim().localeCompare(b.english.trim())
        case 'category':
          return rank(a) - rank(b)
        case 'lines':
          return lines(b) - lines(a)
      }
    }
    return [...kept].sort((a, b) => by(a, b) || entryId(a).localeCompare(entryId(b)))
  }, [terms, termFilter, termSort, series, appearances])

  const exportCsv = async () => {
    try {
      const path = await call(commands.exportSeriesCsv, series.series)
      if (path)
        toast.add({ type: 'success', title: 'Exported Characters & Terms', description: path })
    } catch {
      // The error toast says why.
    }
  }

  const importCsv = async () => {
    try {
      const read = await call(commands.readSeriesCsv, series.series)
      if (read) setCsv(read)
    } catch {
      // The error toast says why.
    }
  }

  const comesUp = (id: string) =>
    Object.entries(appearances[id.trim()] ?? {})
      .map(([chapter, lines]) => `${chapter} ${lines}`)
      .join(' · ') || '—'

  const noEnglish = useMemo(
    () =>
      [...(series.characters ?? []), ...(series.terms ?? [])].filter(
        (entry) => !entry.english && Object.keys(appearances[entry.id] ?? {}).length,
      ),
    [series, appearances],
  )

  const editCharacter = (key: number, edit: Partial<CharacterRow>) =>
    setCharacters((rows) => rows.map((row) => (row.key === key ? { ...row, ...edit } : row)))
  const editTerm = (key: number, edit: Partial<TermRow>) =>
    setTerms((rows) => rows.map((row) => (row.key === key ? { ...row, ...edit } : row)))

  const save = async () => {
    setSaving(true)
    try {
      await saveCast(series.series, { characters, terms })
      // The draft goes once the saved series is back, so the old rows never show in between.
      await Promise.all([refreshSeries(series.series), onSaved?.()])
      setDraft(() => undefined)
    } catch {
      // The error toast says why; the rows stay as typed.
    } finally {
      setSaving(false)
    }
  }

  const discard = () => setDraft(() => undefined)

  return (
    <div className='grid gap-4'>
      {noEnglish.length > 0 && (
        <div className='rounded-lg border border-amber-500/30 bg-amber-500/[0.07] px-3 py-2 text-[11px] leading-5'>
          <strong className='font-semibold'>No English chosen yet:</strong>{' '}
          {noEnglish.map((entry) => `${entry.id} (${comesUp(entry.id)})`).join(', ')}. Send guesses
          these.
        </div>
      )}

      <div className='flex flex-wrap items-center justify-end gap-2'>
        <Button
          variant='outline'
          size='sm'
          className='text-[11px]'
          onClick={() => void exportCsv()}
          title='Characters & Terms as saved, for a spreadsheet'
        >
          <FileDown />
          Export CSV…
        </Button>
        <Button
          variant='outline'
          size='sm'
          className='text-[11px]'
          onClick={() => void importCsv()}
          disabled={dirty}
          title={
            dirty
              ? 'Save or discard your changes first'
              : 'Rows match entries by ID. Shows what changes before saving.'
          }
        >
          <FileUp />
          Import CSV…
        </Button>
      </div>

      <section aria-labelledby='characters-title'>
        <h3 id='characters-title' className='mb-2 text-[12px] font-semibold'>
          Characters <span className='font-normal text-muted-foreground'>{characters.length}</span>
        </h3>
        <div className='overflow-x-auto'>
          <table className='w-full min-w-[760px] table-fixed border-separate border-spacing-0'>
            <colgroup>
              <col className='w-[110px]' />
              <col className='w-[150px]' />
              <col className='w-[90px]' />
              <col className='w-[96px]' />
              <col className='w-[120px]' />
              <col />
              <col className='w-[52px]' />
              <col className='w-[110px]' />
              <col className='w-[32px]' />
            </colgroup>
            <thead>
              <tr>
                {[
                  'ID',
                  'Japanese names',
                  'Reading',
                  'Gender',
                  'English',
                  'Note',
                  'Always send',
                  'Comes up in',
                  '',
                ].map((label, index) => (
                  <Head key={index} label={label} />
                ))}
              </tr>
            </thead>
            <tbody>
              {characters.map((row) => (
                <tr key={row.key} className='align-middle'>
                  <td>
                    <input
                      className={`${cell} font-mono`}
                      value={row.id}
                      onChange={(e) => editCharacter(row.key, { id: e.target.value })}
                      placeholder={slug(row.english) || undefined}
                      aria-label='ID'
                      spellCheck={false}
                    />
                  </td>
                  <td>
                    <input
                      className={cell}
                      value={row.names}
                      onChange={(e) => editCharacter(row.key, { names: e.target.value })}
                      aria-label='Japanese names'
                      lang='ja'
                    />
                  </td>
                  <td>
                    <input
                      className={cell}
                      value={row.reading}
                      onChange={(e) => editCharacter(row.key, { reading: e.target.value })}
                      aria-label='Reading'
                      lang='ja'
                    />
                  </td>
                  <td>
                    <select
                      className={cell}
                      value={row.gender}
                      onChange={(e) => editCharacter(row.key, { gender: e.target.value as Gender })}
                      aria-label='Gender'
                    >
                      {genders.map((gender) => (
                        <option
                          key={gender}
                          value={gender}
                          className='bg-[Canvas] text-[CanvasText]'
                        >
                          {gender}
                        </option>
                      ))}
                    </select>
                  </td>
                  <td>
                    <input
                      className={cell}
                      value={row.english}
                      ref={focusEnglish(row.key)}
                      onChange={(e) => editCharacter(row.key, { english: e.target.value })}
                      aria-label='English'
                    />
                  </td>
                  <td>
                    <input
                      className={cell}
                      value={row.note}
                      onChange={(e) => editCharacter(row.key, { note: e.target.value })}
                      aria-label='Note'
                    />
                  </td>
                  <td className='text-center'>
                    <input
                      type='checkbox'
                      className={pin}
                      checked={row.alwaysSend}
                      onChange={(e) => editCharacter(row.key, { alwaysSend: e.target.checked })}
                      aria-label='Always send'
                    />
                  </td>
                  <td className='truncate px-1.5 text-[10px] text-muted-foreground tabular-nums'>
                    {comesUp(row.id)}
                  </td>
                  <td>
                    <Button
                      variant='ghost'
                      size='icon-xs'
                      aria-label={`Remove ${row.id || 'character'}`}
                      onClick={() => {
                        setCharacters((rows) => rows.filter((other) => other.key !== row.key))
                      }}
                    >
                      <Trash2 />
                    </Button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
        <Button
          variant='outline'
          size='sm'
          className='mt-2 text-[11px]'
          onClick={() => {
            setCharacters((rows) => [...rows, characterRow()])
          }}
        >
          <Plus />
          Add character
        </Button>
      </section>

      <section aria-labelledby='terms-title'>
        <div className='mb-2 flex flex-wrap items-center gap-2'>
          <h3 id='terms-title' className='mr-auto text-[12px] font-semibold'>
            Terms{' '}
            <span className='font-normal text-muted-foreground'>
              {shownTerms.length === terms.length
                ? terms.length
                : `${shownTerms.length} of ${terms.length}`}
            </span>
          </h3>
          <label className='flex items-center gap-1.5 text-[11px] text-muted-foreground'>
            Show
            <select
              className={`${cell} w-auto border-border`}
              value={termFilter}
              onChange={(e) => setTermFilter(e.target.value as TermFilter)}
              aria-label='Show terms of category'
            >
              <option value='all' className='bg-[Canvas] text-[CanvasText]'>
                All categories
              </option>
              {categories.map(([value, name]) => (
                <option key={value} value={value} className='bg-[Canvas] text-[CanvasText]'>
                  {name}
                </option>
              ))}
              <option value='none' className='bg-[Canvas] text-[CanvasText]'>
                No category
              </option>
            </select>
          </label>
          <label className='flex items-center gap-1.5 text-[11px] text-muted-foreground'>
            Sort
            <select
              className={`${cell} w-auto border-border`}
              value={termSort}
              onChange={(e) => setTermSort(e.target.value as TermSort)}
              aria-label='Sort terms by'
            >
              {(
                [
                  ['list', 'List order'],
                  ['id', 'ID'],
                  ['english', 'English'],
                  ['category', 'Category'],
                  ['lines', 'Comes up most'],
                ] as const
              ).map(([value, name]) => (
                <option key={value} value={value} className='bg-[Canvas] text-[CanvasText]'>
                  {name}
                </option>
              ))}
            </select>
          </label>
        </div>
        <div className='overflow-x-auto'>
          <table className='w-full min-w-[760px] table-fixed border-separate border-spacing-0'>
            <colgroup>
              <col className='w-[110px]' />
              <col className='w-[160px]' />
              <col className='w-[150px]' />
              <col className='w-[112px]' />
              <col />
              <col className='w-[52px]' />
              <col className='w-[110px]' />
              <col className='w-[32px]' />
            </colgroup>
            <thead>
              <tr>
                {[
                  'ID',
                  'Japanese forms',
                  'English',
                  'Category',
                  'Note',
                  'Always send',
                  'Comes up in',
                  '',
                ].map((label, index) => (
                  <Head key={index} label={label} />
                ))}
              </tr>
            </thead>
            <tbody>
              {shownTerms.map((row) => (
                <tr key={row.key}>
                  <td>
                    <input
                      className={`${cell} font-mono`}
                      value={row.id}
                      onChange={(e) => editTerm(row.key, { id: e.target.value })}
                      placeholder={slug(row.english) || undefined}
                      aria-label='ID'
                      spellCheck={false}
                    />
                  </td>
                  <td>
                    <input
                      className={cell}
                      value={row.forms}
                      onChange={(e) => editTerm(row.key, { forms: e.target.value })}
                      aria-label='Japanese forms'
                      lang='ja'
                    />
                  </td>
                  <td>
                    <input
                      className={cell}
                      value={row.english}
                      ref={focusEnglish(row.key)}
                      onChange={(e) => editTerm(row.key, { english: e.target.value })}
                      aria-label='English'
                    />
                  </td>
                  <td>
                    <select
                      className={cell}
                      value={row.category ?? ''}
                      onChange={(e) =>
                        editTerm(row.key, {
                          category: (e.target.value || null) as Category | null,
                        })
                      }
                      aria-label='Category'
                    >
                      <option value='' className='bg-[Canvas] text-[CanvasText]'>
                        —
                      </option>
                      {categories.map(([value, name]) => (
                        <option key={value} value={value} className='bg-[Canvas] text-[CanvasText]'>
                          {name}
                        </option>
                      ))}
                    </select>
                  </td>
                  <td>
                    <input
                      className={cell}
                      value={row.note}
                      onChange={(e) => editTerm(row.key, { note: e.target.value })}
                      aria-label='Note'
                    />
                  </td>
                  <td className='text-center'>
                    <input
                      type='checkbox'
                      className={pin}
                      checked={row.alwaysSend}
                      onChange={(e) => editTerm(row.key, { alwaysSend: e.target.checked })}
                      aria-label='Always send'
                    />
                  </td>
                  <td className='truncate px-1.5 text-[10px] text-muted-foreground tabular-nums'>
                    {comesUp(row.id)}
                  </td>
                  <td>
                    <Button
                      variant='ghost'
                      size='icon-xs'
                      aria-label={`Remove ${row.id || 'term'}`}
                      onClick={() => {
                        setTerms((rows) => rows.filter((other) => other.key !== row.key))
                      }}
                    >
                      <Trash2 />
                    </Button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
        <Button
          variant='outline'
          size='sm'
          className='mt-2 text-[11px]'
          onClick={() => {
            const row = termRow()
            if (termFilter !== 'all' && termFilter !== 'none') row.category = termFilter
            setTerms((rows) => [...rows, row])
          }}
        >
          <Plus />
          Add term
        </Button>
      </section>

      <div className='sticky bottom-0 flex items-center justify-end gap-2 border-t border-border/70 bg-[var(--surface-canvas)] py-3'>
        {dirty && (
          <span className='mr-auto text-[10px] text-muted-foreground'>Unsaved changes</span>
        )}
        <Button
          variant='outline'
          size='sm'
          className='text-[11px]'
          onClick={discard}
          disabled={!dirty || saving}
        >
          Discard
        </Button>
        <Button
          size='sm'
          className='text-[11px]'
          onClick={() => void save()}
          disabled={!dirty || saving}
        >
          {saving ? 'Saving…' : dirty ? 'Save changes' : 'Saved'}
        </Button>
      </div>

      <CsvImportDialog
        series={series.series}
        read={csv}
        onClose={() => setCsv(null)}
        onSaved={() => Promise.all([refreshSeries(series.series), onSaved?.()]).then(() => {})}
      />
    </div>
  )
}
