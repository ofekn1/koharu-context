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
import { Textarea } from '@koharu/ui/components/textarea'

import { refreshSeries } from './api'
import { optional } from './format'

/** The title and the summary shown beside the cover. */
export function DetailsDialog({
  series,
  open,
  onOpenChange,
}: {
  series: Series
  open: boolean
  onOpenChange: (open: boolean) => void
}) {
  const [title, setTitle] = useState('')
  const [summary, setSummary] = useState('')
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    if (!open) return
    setTitle(series.title ?? series.series)
    setSummary(series.summary ?? '')
  }, [open, series])

  const save = async (event: FormEvent) => {
    event.preventDefault()
    if (!title.trim() || busy) return
    setBusy(true)
    try {
      await call(
        commands.saveSeriesDetails,
        series.series,
        title,
        optional(summary),
        series.synopsis,
        series.notes,
        series.style ?? null,
      )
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
          <DialogTitle className='text-[15px]'>Series details</DialogTitle>
          <DialogDescription className='text-[11px]'>
            The folder keeps its short name, <span className='font-mono'>{series.series}</span>.
          </DialogDescription>
        </DialogHeader>
        <form
          id='series-details'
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
          <label className='grid grid-cols-1 gap-1.5 text-[11px] font-medium'>
            Summary
            <Textarea
              value={summary}
              onChange={(event) => setSummary(event.target.value)}
              placeholder='A few lines about the series, shown beside its cover.'
              disabled={busy}
              className='min-h-32 text-[12px] leading-5'
            />
            <span className='text-[10px] font-normal text-muted-foreground'>
              Send gets it while the series&apos; switch in Series notes is on: two or three
              sentences of who and where, nothing past the chapters you send.
            </span>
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
          <Button type='submit' form='series-details' disabled={!title.trim() || busy}>
            Save
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
