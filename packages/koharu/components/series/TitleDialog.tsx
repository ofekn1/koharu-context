'use client'

import { useEffect, useState, type FormEvent } from 'react'

import { call } from '@/lib/backend'
import { commands, type Series } from '@koharu/bridge/protocol'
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

import { refreshSeries } from './api'

/** The series' title. The summary beside the cover is edited in Series notes, beside the switch
 * that sends it. */
export function TitleDialog({
  series,
  open,
  onOpenChange,
}: {
  series: Series
  open: boolean
  onOpenChange: (open: boolean) => void
}) {
  const [title, setTitle] = useState('')
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    if (!open) return
    setTitle(series.title ?? series.series)
  }, [open, series])

  const save = async (event: FormEvent) => {
    event.preventDefault()
    if (!title.trim() || busy) return
    setBusy(true)
    try {
      await call(commands.saveSeriesTitle, series.series, title)
      await refreshSeries(series.series)
      onOpenChange(false)
    } catch {
      // The error toast says why.
    } finally {
      setBusy(false)
    }
  }

  return (
    <Dialog open={open} onOpenChange={(next) => !busy && onOpenChange(next)}>
      <DialogContent className='grid-cols-1 gap-4 p-5 sm:max-w-lg'>
        <DialogHeader>
          <DialogTitle className='text-[15px]'>Title</DialogTitle>
          <DialogDescription className='text-[11px]'>
            The folder keeps its short name, <span className='font-mono'>{series.series}</span>.
          </DialogDescription>
        </DialogHeader>
        <form
          id='series-title'
          className='grid grid-cols-1 gap-3'
          onSubmit={(event) => void save(event)}
        >
          <label className='grid grid-cols-1 gap-1.5 text-[11px] font-medium'>
            Title
            <Input
              value={title}
              onChange={(event) => setTitle(event.target.value)}
              autoComplete='off'
              disabled={busy}
              className='h-9 text-[12px]'
            />
          </label>
        </form>
        <DialogFooter className='-mx-5 -mb-5 px-5'>
          <Button
            type='button'
            variant='outline'
            onClick={() => onOpenChange(false)}
            disabled={busy}
          >
            Cancel
          </Button>
          <Button type='submit' form='series-title' disabled={!title.trim() || busy}>
            Save
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
