'use client'

import { FileArchive, Folders, LoaderCircle } from 'lucide-react'
import { useEffect, useState } from 'react'

import { call } from '@/lib/backend'
import { commands, type BatchChapter, type Series } from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@koharu/ui/components/dialog'
import { Input } from '@koharu/ui/components/input'
import { toast } from '@koharu/ui/components/toast'
import { cn } from '@koharu/ui/lib/utils'

import { refreshSeries } from './api'
import { plural } from './format'

const sources = [
  {
    value: 'folder',
    label: 'A folder of chapters',
    hint: 'Each folder of pages, CBZ, RAR or PDF in it',
    icon: Folders,
  },
  {
    value: 'files',
    label: 'Archive or PDF files',
    hint: 'Each file is a chapter',
    icon: FileArchive,
  },
] as const

/** Why a row can't be added, or null. */
function problem(id: string, taken: Set<string>, ids: string[]): string | null {
  if (!id) return 'Needs an ID'
  if (taken.has(id)) return 'The series has it'
  if (ids.filter((other) => other === id).length > 1) return 'Twice in the list'
  return null
}

/** Several chapters at once: pick them, check the IDs, then add them without opening. */
export function AddChaptersDialog({
  series,
  open,
  onOpenChange,
}: {
  series: Series
  open: boolean
  onOpenChange: (open: boolean) => void
}) {
  const [rows, setRows] = useState<BatchChapter[] | null>(null)
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    if (open) setRows(null)
  }, [open])

  const taken = new Set((series.chapters ?? []).map((chapter) => chapter.id))
  const ids = (rows ?? []).map((row) => row.id.trim())
  const problems = ids.map((id) => problem(id, taken, ids))
  const ready = rows !== null && rows.length > 0 && problems.every((found) => found === null)

  const pick = async (source: 'folder' | 'files') => {
    setBusy(true)
    try {
      const picked = await call(commands.pickChapterBatch, source)
      if (picked) setRows(picked)
    } catch {
      // The error toast says why.
    } finally {
      setBusy(false)
    }
  }

  const add = async () => {
    if (!rows || !ready || busy) return
    setBusy(true)
    const pending = toast.add({
      type: 'loading',
      title: `Adding ${plural(rows.length, 'chapter')}…`,
      timeout: 0,
    })
    try {
      const added = await call(
        commands.addSeriesChapters,
        series.series,
        rows.map((row) => ({ id: row.id.trim(), source: row.source })),
      )
      toast.close(pending)
      const failed = added.filter((chapter) => chapter.error)
      const done = added.length - failed.length
      if (done) toast.add({ type: 'success', title: `Added ${plural(done, 'chapter')}` })
      for (const chapter of failed) {
        toast.add({
          type: 'error',
          title: `${chapter.id} wasn't added`,
          description: chapter.error ?? undefined,
          timeout: 0,
        })
      }
      onOpenChange(false)
    } catch {
      // The error toast says why; nothing was added.
      toast.close(pending)
    } finally {
      setBusy(false)
      await refreshSeries(series.series)
    }
  }

  return (
    <Dialog open={open} onOpenChange={(next) => !busy && onOpenChange(next)}>
      <DialogContent className='grid-cols-1 gap-4 p-5 sm:max-w-lg'>
        <DialogHeader>
          <DialogTitle className='text-[15px]'>Add several chapters</DialogTitle>
          <DialogDescription className='text-[11px]'>
            Each becomes a chapter in name order, with its ID from its name. Nothing is made until
            you check the list and add them. They aren&apos;t opened.
          </DialogDescription>
        </DialogHeader>

        {rows === null ? (
          <div className='grid gap-1.5'>
            {sources.map(({ value, label, hint, icon: Icon }) => (
              <button
                key={value}
                type='button'
                disabled={busy}
                onClick={() => void pick(value)}
                className='flex items-center gap-3 rounded-lg border border-border/80 px-3 py-2 text-left text-[11px] transition-colors hover:bg-foreground/[0.03] disabled:opacity-60'
              >
                <Icon className='size-4 shrink-0 text-muted-foreground' />
                <span className='min-w-0'>
                  <span className='block font-medium'>{label}</span>
                  <span className='block text-[10px] text-muted-foreground'>{hint}</span>
                </span>
              </button>
            ))}
          </div>
        ) : (
          <ul
            aria-label='New chapters'
            className='max-h-[50vh] overflow-y-auto rounded-lg border border-border/80'
          >
            {rows.map((row, index) => (
              <li
                key={row.source}
                className='grid grid-cols-[96px_minmax(0,1fr)_auto] items-center gap-3 border-b border-border/60 px-3 py-1.5 last:border-b-0'
              >
                <Input
                  value={row.id}
                  aria-label={`ID for ${row.name}`}
                  aria-invalid={problems[index] !== null}
                  onChange={(event) =>
                    setRows((current) =>
                      (current ?? []).map((other, at) =>
                        at === index ? { ...other, id: event.target.value } : other,
                      ),
                    )
                  }
                  autoComplete='off'
                  spellCheck={false}
                  disabled={busy}
                  className='h-7 font-mono text-[11px]'
                />
                <span className='truncate text-[11px]' title={row.source}>
                  {row.name}
                </span>
                <span
                  className={cn(
                    'text-[10px] whitespace-nowrap',
                    problems[index] ? 'text-destructive' : 'text-muted-foreground',
                  )}
                >
                  {problems[index] ?? 'New'}
                </span>
              </li>
            ))}
          </ul>
        )}

        <DialogFooter className='-mx-5 -mb-5 px-5'>
          {rows !== null && (
            <Button
              type='button'
              variant='ghost'
              className='mr-auto'
              onClick={() => setRows(null)}
              disabled={busy}
            >
              Pick again
            </Button>
          )}
          <Button
            type='button'
            variant='outline'
            onClick={() => onOpenChange(false)}
            disabled={busy}
          >
            Cancel
          </Button>
          {rows !== null && (
            <Button type='button' onClick={() => void add()} disabled={!ready || busy}>
              {busy && <LoaderCircle className='animate-spin' />}
              Add {plural(rows.length, 'chapter')}
            </Button>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
