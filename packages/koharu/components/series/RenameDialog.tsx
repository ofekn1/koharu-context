'use client'

import { useEffect, useState, type FormEvent } from 'react'

import { call } from '@/lib/backend'
import { pageKey, pagesKey, projectKey, refresh } from '@/lib/queries'
import { commands, type ChapterState } from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import { Checkbox } from '@koharu/ui/components/checkbox'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@koharu/ui/components/dialog'
import { Input } from '@koharu/ui/components/input'

import { refreshSeries } from './api'
import { optional } from './format'

/** A chapter's ID and title. A new ID moves its project, runs, labels and export. */
export function RenameDialog({
  series,
  chapter,
  taken,
  onClose,
}: {
  series: string
  chapter: ChapterState | null
  /** The series' other chapter IDs. */
  taken: string[]
  onClose: () => void
}) {
  const [id, setId] = useState('')
  const [title, setTitle] = useState('')
  const [backUp, setBackUp] = useState(true)
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    if (!chapter) return
    setId(chapter.id)
    setTitle(chapter.title ?? '')
    setBackUp(true)
  }, [chapter])

  if (!chapter) return null
  const newId = id.trim()
  const moving = newId !== chapter.id
  const clash = moving && taken.includes(newId)

  const save = async (event: FormEvent) => {
    event.preventDefault()
    if (!newId || clash || busy) return
    setBusy(true)
    try {
      // A cancelled backup dialog stops the rename.
      if (moving && backUp && !(await call(commands.backUpSeries, series))) return
      await call(commands.renameSeriesChapter, series, chapter.id, newId, optional(title))
      await refresh(projectKey, pagesKey, pageKey)
      await refreshSeries(series)
      onClose()
    } catch {
      // The error toast says why.
    } finally {
      setBusy(false)
    }
  }

  return (
    <Dialog open onOpenChange={(open) => !open && !busy && onClose()}>
      <DialogContent className='grid-cols-1 gap-4 p-5 sm:max-w-md'>
        <DialogHeader>
          <DialogTitle className='text-[15px]'>Rename {chapter.id}</DialogTitle>
          <DialogDescription className='text-[11px]'>
            A new ID moves the chapter&apos;s project, its runs, its labels and its export, and
            closes it first if it&apos;s open.
          </DialogDescription>
        </DialogHeader>
        <form
          id='rename-chapter'
          className='grid grid-cols-1 gap-3'
          onSubmit={(event) => void save(event)}
        >
          <label className='grid grid-cols-1 gap-1.5 text-[11px] font-medium'>
            ID
            <Input
              value={id}
              onChange={(event) => setId(event.target.value)}
              autoComplete='off'
              disabled={busy}
              aria-invalid={clash}
              className='h-9 font-mono text-[12px]'
            />
            {clash && (
              <span className='text-[10px] font-normal text-destructive'>
                The series already has a chapter {newId}.
              </span>
            )}
          </label>
          <label className='grid grid-cols-1 gap-1.5 text-[11px] font-medium'>
            Title
            <Input
              value={title}
              onChange={(event) => setTitle(event.target.value)}
              placeholder='Optional'
              autoComplete='off'
              disabled={busy}
              className='h-9 text-[12px]'
            />
          </label>
          {moving && (
            <label className='flex items-center gap-2 text-[11px]'>
              <Checkbox
                checked={backUp}
                onCheckedChange={(checked) => setBackUp(checked)}
                disabled={busy}
              />
              Back up the series first
            </label>
          )}
        </form>
        <DialogFooter className='-mx-5 -mb-5 px-5'>
          <Button type='button' variant='outline' onClick={onClose} disabled={busy}>
            Cancel
          </Button>
          <Button type='submit' form='rename-chapter' disabled={!newId || clash || busy}>
            {moving ? 'Rename' : 'Save'}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
