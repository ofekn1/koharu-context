'use client'

import { useQuery } from '@tanstack/react-query'
import { Trash2 } from 'lucide-react'
import { useState } from 'react'

import { call } from '@/lib/backend'
import { pageKey, pagesKey, projectKey, refresh } from '@/lib/queries'
import { commands, type ChapterState } from '@koharu/bridge/protocol'
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogMedia,
  AlertDialogTitle,
} from '@koharu/ui/components/alert-dialog'
import { Checkbox } from '@koharu/ui/components/checkbox'

import { dropDrafts, refreshSeries } from './api'
import { plural } from './format'

/** A chapter, or the whole series when `chapter` is left out. */
export type DeleteTarget = {
  series: string
  title: string
  chapters: ChapterState[]
  chapter?: string
}

/** "ch01–04": the first and last IDs, the last without the prefix they share. */
function span(chapters: ChapterState[]): string {
  const first = chapters[0]?.id ?? ''
  const last = chapters.at(-1)?.id ?? ''
  if (chapters.length < 2) return first
  const prefix = /^\D*/.exec(first)?.[0] ?? ''
  return `${first}–${prefix && last.startsWith(prefix) ? last.slice(prefix.length) : last}`
}

/** Upstream's destructive Delete dialog (the start page's), for a chapter or a series. What goes,
 * goes to the Recycle Bin. A chapter's runs and labels stay unless the box is ticked: later Sends
 * are measured against the saved runs. */
export function DeleteDialog({
  target,
  onClose,
  onDeleted,
}: {
  target: DeleteTarget | null
  onClose: () => void
  onDeleted?: () => void
}) {
  const [withRuns, setWithRuns] = useState(false)
  const [busy, setBusy] = useState(false)
  const deleting = useQuery({
    queryKey: ['series-deleting', target?.series, target?.chapter ?? null],
    queryFn: () => call(commands.getSeriesDeleting, target?.series ?? '', target?.chapter ?? null),
    enabled: target !== null,
    staleTime: 0,
  })

  const chapters = target?.chapter
    ? target.chapters.filter((chapter) => chapter.id === target.chapter)
    : (target?.chapters ?? [])
  const pages = chapters.reduce((sum, chapter) => sum + chapter.pages, 0)
  const runs = deleting.data?.runs ?? 0
  const labels = deleting.data?.labels ?? 0

  const kept = [runs && `its ${plural(runs, 'Send run')}`, labels && 'its labels']
    .filter(Boolean)
    .join(' and ')
  const goes = target?.chapter
    ? `${target.chapter}${pages ? `, ${plural(pages, 'page')},` : ''} goes to the Recycle Bin and leaves the series.`
    : `The whole series folder goes to the Recycle Bin: ${[
        chapters.length ? span(chapters) : 'no chapters',
        pages && plural(pages, 'page'),
        runs && plural(runs, 'run'),
        labels && `${labels} labels ${labels === 1 ? 'file' : 'files'}`,
      ]
        .filter(Boolean)
        .join(', ')}.`

  const close = () => {
    setWithRuns(false)
    onClose()
  }

  const remove = async () => {
    if (!target || busy) return
    setBusy(true)
    try {
      if (target.chapter) {
        await call(commands.deleteSeriesChapter, target.series, target.chapter, withRuns)
      } else {
        await call(commands.deleteSeries, target.series)
        dropDrafts(target.series)
      }
      onDeleted?.()
      close()
      await refresh(projectKey, pagesKey, pageKey)
      await refreshSeries(target.chapter ? target.series : undefined)
    } catch {
      // The error toast says why; nothing was taken out of the series.
    } finally {
      setBusy(false)
    }
  }

  return (
    <AlertDialog
      open={target !== null}
      onOpenChange={(open) => {
        if (!open && !busy) close()
      }}
    >
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogMedia className='bg-destructive/10 text-destructive'>
            <Trash2 className='size-5' />
          </AlertDialogMedia>
          <AlertDialogTitle>
            Delete {target?.chapter ?? target?.title ?? 'series'}?
          </AlertDialogTitle>
          <AlertDialogDescription>
            {goes} You can restore it from the Recycle Bin.
          </AlertDialogDescription>
        </AlertDialogHeader>
        {target?.chapter && kept && (
          <label className='flex items-start gap-2 text-[11px] leading-5'>
            <Checkbox
              checked={withRuns}
              onCheckedChange={(on) => setWithRuns(on === true)}
              disabled={busy}
              className='mt-1 size-3.5'
            />
            <span>
              Also delete {kept}.{' '}
              <span className='text-muted-foreground'>
                Kept otherwise, to compare later Sends against.
              </span>
            </span>
          </label>
        )}
        <AlertDialogFooter>
          <AlertDialogCancel disabled={busy}>Cancel</AlertDialogCancel>
          <AlertDialogAction
            variant='destructive'
            disabled={busy || deleting.isPending}
            aria-busy={busy}
            onClick={() => void remove()}
          >
            {busy ? 'Deleting…' : 'Delete'}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}
