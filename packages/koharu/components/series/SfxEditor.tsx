'use client'

import { Plus, Trash2 } from 'lucide-react'
import { useMemo, useState } from 'react'

import { call } from '@/lib/backend'
import { refresh } from '@/lib/queries'
import { commands, type Sfx } from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import { ScrollArea } from '@koharu/ui/components/scroll-area'

import { sfxKey, useDraft, useSfxGlossary } from './api'
import { optional, splitList } from './format'

const cell =
  'h-7 w-full min-w-0 rounded-md border border-transparent bg-transparent px-1.5 text-[11px] outline-none hover:border-border focus:border-ring focus:bg-background'

// Rows hold the forms as typed, so a comma can be typed before the next form.
type Row = { key: number; forms: string; english: string; note: string }

let nextKey = 0

function sfxRow(sfx?: Sfx): Row {
  return {
    key: nextKey++,
    forms: (sfx?.source_ja ?? []).join(', '),
    english: sfx?.english ?? '',
    note: sfx?.note ?? '',
  }
}

/** Saves the SFX list as edited. A row left empty is dropped; a half-filled one is refused, and
 * the error toast says why. */
async function saveSfx(rows: Row[]): Promise<void> {
  const sfx = rows
    .filter((row) => row.forms.trim() || row.english.trim() || row.note.trim())
    .map((row) => ({
      source_ja: splitList(row.forms),
      english: row.english.trim(),
      note: optional(row.note),
    }))
  await call(commands.saveSfxGlossary, sfx)
  await refresh(sfxKey)
}

const owner = { series: null, editor: 'SFX glossary', save: saveSfx }

/** The SFX glossary shared by every series, opened from the series list. A block of type
 * sfx picks from it, which writes the first form and the English on the block as the user's. Send
 * never gets it. */
export function SfxEditor() {
  const glossary = useSfxGlossary()
  const saved = useMemo(() => (glossary.data ?? []).map(sfxRow), [glossary.data])
  // Kept under the series home's drafts, so opening a series and coming back loses nothing.
  const [draft, setDraft] = useDraft<Row[]>('sfx', owner)
  const rows = draft ?? saved
  const dirty = draft !== undefined
  const [saving, setSaving] = useState(false)
  const edit = (change: (rows: Row[]) => Row[]) => setDraft((current) => change(current ?? saved))
  const editRow = (key: number, change: Partial<Row>) =>
    edit((rows) => rows.map((row) => (row.key === key ? { ...row, ...change } : row)))

  const save = async () => {
    setSaving(true)
    try {
      await saveSfx(rows)
      setDraft(() => undefined)
    } catch {
      // The error toast says why; the rows stay as typed.
    } finally {
      setSaving(false)
    }
  }

  return (
    <ScrollArea className='size-full'>
      <div className='mx-auto grid w-full max-w-[1040px] gap-4 px-8 py-8'>
        <header>
          <h1 className='text-[24px] font-semibold tracking-[-0.03em]'>SFX glossary</h1>
          <p className='mt-1 max-w-[72ch] text-[12px] leading-[1.65] text-muted-foreground'>
            Sound effects and the English you chose for them, shared by every series. On a block
            whose type is sfx, pick one to write its first Japanese form and its English on the
            block. Send doesn&apos;t get this list.
          </p>
        </header>

        {glossary.isError ? (
          <p className='text-[12px] text-destructive'>
            The SFX glossary didn&apos;t load: {String(glossary.error)}
          </p>
        ) : (
          <section aria-label='SFX'>
            {rows.length > 0 && (
              <table className='w-full table-fixed border-separate border-spacing-0'>
                <colgroup>
                  <col className='w-[200px]' />
                  <col className='w-[200px]' />
                  <col />
                  <col className='w-[32px]' />
                </colgroup>
                <thead>
                  <tr>
                    {['Japanese forms', 'English', 'Note', ''].map((label, index) => (
                      <th
                        key={index}
                        className='px-1.5 pb-1.5 text-left text-[10px] font-medium text-muted-foreground'
                        title={label === 'Japanese forms' ? 'Separate with commas.' : undefined}
                      >
                        {label}
                      </th>
                    ))}
                  </tr>
                </thead>
                <tbody>
                  {rows.map((row) => (
                    <tr key={row.key}>
                      <td>
                        <input
                          className={cell}
                          value={row.forms}
                          onChange={(e) => editRow(row.key, { forms: e.target.value })}
                          aria-label='Japanese forms'
                          lang='ja'
                        />
                      </td>
                      <td>
                        <input
                          className={cell}
                          value={row.english}
                          onChange={(e) => editRow(row.key, { english: e.target.value })}
                          aria-label='English'
                        />
                      </td>
                      <td>
                        <input
                          className={cell}
                          value={row.note}
                          onChange={(e) => editRow(row.key, { note: e.target.value })}
                          aria-label='Note'
                        />
                      </td>
                      <td>
                        <Button
                          variant='ghost'
                          size='icon-xs'
                          aria-label={`Remove ${row.english || 'SFX'}`}
                          onClick={() =>
                            edit((rows) => rows.filter((other) => other.key !== row.key))
                          }
                        >
                          <Trash2 />
                        </Button>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
            <Button
              variant='outline'
              size='sm'
              className='mt-2 text-[11px]'
              onClick={() => edit((rows) => [...rows, sfxRow()])}
            >
              <Plus />
              Add SFX
            </Button>
          </section>
        )}

        <div className='sticky bottom-0 flex items-center justify-end gap-2 border-t border-border/70 bg-[var(--surface-canvas)] py-3'>
          {dirty && (
            <span className='mr-auto text-[10px] text-muted-foreground'>Unsaved changes</span>
          )}
          <Button
            variant='outline'
            size='sm'
            className='text-[11px]'
            onClick={() => setDraft(() => undefined)}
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
      </div>
    </ScrollArea>
  )
}
