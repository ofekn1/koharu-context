import { QueryClientProvider } from '@tanstack/react-query'
import { render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, expect, it, vi } from 'vitest'

import { castRows, found, rebase, type CastDraft } from '@/components/series/cast'
import { CastEditor } from '@/components/series/CastEditor'
import { queryClient } from '@/lib/queries'
import {
  commands,
  type Character,
  type Series,
  type SeriesOverview,
  type Term,
} from '@koharu/bridge/protocol'
import { Dialog, DialogContent } from '@koharu/ui/components/dialog'

const character = (id: string, fields: Partial<Character> = {}): Character => ({
  id,
  names_ja: [`${id}-ja`],
  reading: null,
  gender: 'unknown',
  english: id,
  note: null,
  always_send: false,
  ...fields,
})
const term = (id: string, fields: Partial<Term> = {}): Term => ({
  id,
  source_ja: [`${id}-ja`],
  english: id,
  note: null,
  always_send: false,
  category: null,
  ...fields,
})
const series = (characters: Character[], terms: Term[] = []) =>
  ({ series: 'test-series', title: 'Test', chapters: [], characters, terms }) as unknown as Series

/** A draft on `from`, with `edit` made to its rows. */
function draftOn(from: Series, edit: (draft: CastDraft) => Partial<CastDraft>): CastDraft {
  const base = castRows(from)
  const draft = { ...base, base }
  return { ...draft, ...edit(draft) }
}
const english = (draft: CastDraft | undefined) =>
  draft?.characters.map((row) => `${row.id}: ${row.english}`)

describe('unsaved Characters & Terms over a newer save', () => {
  it('takes in new entries and other fields, and keeps the edits', () => {
    const draft = draftOn(series([character('tomo'), character('aki')]), ({ characters }) => ({
      characters: characters.map((row) => (row.id === 'tomo' ? { ...row, english: 'Mine' } : row)),
    }))
    const next = rebase(
      draft,
      series(
        [
          character('tomo', { note: 'theirs' }),
          character('aki', { english: 'Akira' }),
          character('rin'),
        ],
        [term('guild')],
      ),
    )
    expect(english(next)).toEqual(['tomo: Mine', 'aki: Akira', 'rin: rin'])
    expect(next?.characters[0]).toMatchObject({ note: 'theirs', key: draft.characters[0]?.key })
    expect(next?.terms.map((row) => row.id)).toEqual(['guild'])
  })

  it("lets the user's value stand where both changed a field", () => {
    const draft = draftOn(series([character('tomo')]), ({ characters }) => ({
      characters: characters.map((row) => ({ ...row, english: 'Mine' })),
    }))
    expect(english(rebase(draft, series([character('tomo', { english: 'Theirs' })])))).toEqual([
      'tomo: Mine',
    ])
  })

  it('keeps a deleted row deleted and a renamed one renamed', () => {
    const from = series([character('tomo'), character('aki')])
    const draft = draftOn(from, ({ characters }) => ({
      characters: characters.slice(1).map((row) => ({ ...row, id: 'akira' })),
    }))
    const next = rebase(
      draft,
      series([character('tomo', { note: 'x' }), character('aki', { note: 'y' })]),
    )
    expect(next?.characters.map((row) => [row.id, row.note])).toEqual([['akira', 'y']])
  })

  it('drops a row deleted elsewhere, unless the user changed it', () => {
    const draft = draftOn(series([character('tomo'), character('aki')]), ({ characters }) => ({
      characters: characters.map((row) => (row.id === 'tomo' ? { ...row, note: 'mine' } : row)),
    }))
    expect(rebase(draft, series([]))?.characters.map((row) => row.id)).toEqual(['tomo'])
  })

  it('makes one entry of the same new one added twice', () => {
    const draft = draftOn(series([]), () => ({
      characters: castRows(series([character('rin', { english: 'Mine' })])).characters,
    }))
    const next = rebase(draft, series([character('rin', { english: 'Rin', note: 'theirs' })]))
    expect(next?.characters).toHaveLength(1)
    expect(next?.characters[0]).toMatchObject({ english: 'Mine', note: 'theirs' })
  })

  it('has nothing left once what was edited is saved', () => {
    const draft = draftOn(series([character('tomo')]), ({ characters }) => ({
      characters: characters.map((row) => ({ ...row, names: 'a,b ' })),
    }))
    expect(rebase(draft, series([character('tomo', { names_ja: ['a', 'b'] })]))).toBeUndefined()
  })

  it('shows an entry an agent added beside an edit, and saves both', async () => {
    const user = userEvent.setup()
    const before = series([character('tomo')])
    const after = series([character('tomo'), character('rin')])
    const show = (shown: Series) => (
      <QueryClientProvider client={queryClient}>
        <CastEditor overview={{ series: shown, appearances: {} } as unknown as SeriesOverview} />
      </QueryClientProvider>
    )
    vi.spyOn(commands, 'readSeries').mockResolvedValue(
      series([character('tomo'), character('rin'), character('late')]),
    )
    const save = vi.spyOn(commands, 'saveSeriesCast').mockResolvedValue(null)
    const { rerender } = render(show(before))
    const cell = screen.getAllByRole('textbox', { name: 'Note' })[0]!
    await user.type(cell, 'mine')
    rerender(show(after))
    expect(await screen.findByDisplayValue('rin-ja')).toBeInTheDocument()
    expect(screen.getByDisplayValue('mine')).toBeInTheDocument()
    await user.click(screen.getByRole('button', { name: 'Save changes' }))
    // `late` was saved after the last refresh.
    await waitFor(() =>
      expect(save).toHaveBeenCalledWith(
        'test-series',
        [character('tomo', { note: 'mine' }), character('rin'), character('late')],
        [],
      ),
    )
  })
})

describe('searching Characters & Terms', () => {
  it('finds a row by its ID, its Japanese or its English, whatever the case, width or accents', () => {
    const { characters, terms } = castRows(
      series(
        [character('tomo', { names_ja: ['朋美', 'トモ'], reading: 'ともみ', english: 'Tomomi' })],
        [term('party', { source_ja: ['赤い翼'], english: 'Roter Flügel', note: 'a guild' })],
      ),
    )
    const finds = (query: string) =>
      [...characters, ...terms].filter((row) => found(query, row)).map((row) => row.id)
    for (const query of ['tomo', 'MOMI', '朋', 'ﾄﾓ', 'ともみ'])
      expect(finds(query)).toEqual(['tomo'])
    for (const query of ['part', '翼', 'flugel', 'Ｒｏｔｅｒ', ' flügel ']) {
      expect(finds(query)).toEqual(['party'])
    }
    expect(finds('guild')).toEqual([])
    expect(finds('ドモ')).toEqual([])
    expect(finds('')).toEqual(['tomo', 'party'])
  })

  it('leaves only the rows found, and keeps the one being edited and one just added', async () => {
    const user = userEvent.setup()
    const shown = series([character('tomo'), character('aki')], [term('tomodachi'), term('guild')])
    render(
      <QueryClientProvider client={queryClient}>
        <CastEditor overview={{ series: shown, appearances: {} } as unknown as SeriesOverview} />
      </QueryClientProvider>,
    )
    const ids = () =>
      screen.getAllByRole<HTMLInputElement>('textbox', { name: 'ID' }).map((cell) => cell.value)
    const box = screen.getByRole('textbox', { name: 'Search characters and terms' })
    await user.type(box, 'tomo')
    expect(ids()).toEqual(['tomo', 'tomodachi'])
    expect(screen.getByRole('heading', { name: 'Characters 1 of 2' })).toBeInTheDocument()

    const id = screen.getAllByRole('textbox', { name: 'ID' })[0]!
    await user.clear(id)
    await user.type(id, 'rin')
    for (const name of ['English', 'Japanese names']) {
      const cell = screen.getAllByRole('textbox', { name })[0]!
      await user.clear(cell)
      await user.type(cell, 'rin')
    }
    expect(ids()).toEqual(['rin', 'tomodachi'])
    await user.click(screen.getByRole('button', { name: 'Add character' }))
    expect(ids()).toEqual(['rin', '', 'tomodachi'])

    await user.type(box, 'd')
    expect(ids()).toEqual(['tomodachi'])
    await user.click(screen.getByRole('button', { name: 'Clear search' }))
    expect(ids()).toEqual(['rin', 'aki', '', 'tomodachi', 'guild'])
  })

  it.each(['Save changes', 'Discard'])('filters a row held again after %s', async (button) => {
    const user = userEvent.setup()
    // The series shown stays the same, so its rows keep their keys, as after a discard.
    const shown = series([character('tomo'), character('aki')])
    vi.spyOn(commands, 'readSeries').mockResolvedValue(shown)
    vi.spyOn(commands, 'saveSeriesCast').mockResolvedValue(null)
    render(
      <QueryClientProvider client={queryClient}>
        <CastEditor overview={{ series: shown, appearances: {} } as unknown as SeriesOverview} />
      </QueryClientProvider>,
    )
    const ids = () =>
      screen.queryAllByRole<HTMLInputElement>('textbox', { name: 'ID' }).map((cell) => cell.value)
    // Found by an edit that isn't saved, and held once it's worked on.
    await user.type(screen.getAllByRole('textbox', { name: 'English' })[1]!, 'zed')
    await user.type(screen.getByRole('textbox', { name: 'Search characters and terms' }), 'zed')
    await user.click(screen.getByRole('textbox', { name: 'English' }))
    expect(ids()).toEqual(['aki'])
    await user.click(screen.getByRole('button', { name: button }))
    await waitFor(() => expect(ids()).toEqual([]))
  })

  it('clears the search with Escape before the dialog around it closes', async () => {
    const user = userEvent.setup()
    const close = vi.fn()
    render(
      <QueryClientProvider client={queryClient}>
        <Dialog open onOpenChange={close}>
          <DialogContent>
            <CastEditor
              overview={
                {
                  series: series([character('tomo')]),
                  appearances: {},
                } as unknown as SeriesOverview
              }
            />
          </DialogContent>
        </Dialog>
      </QueryClientProvider>,
    )
    const box = screen.getByRole('textbox', { name: 'Search characters and terms' })
    await user.type(box, 'tomo{Escape}')
    expect(box).toHaveValue('')
    expect(close).not.toHaveBeenCalled()
    await user.type(box, '{Escape}')
    expect(close).toHaveBeenCalled()
  })
})
