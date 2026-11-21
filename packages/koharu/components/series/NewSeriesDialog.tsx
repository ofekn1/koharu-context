'use client'

import { FileJson, X } from 'lucide-react'
import { useState, type FormEvent } from 'react'

import { call } from '@/lib/backend'
import { commands, type SeriesImport } from '@koharu/bridge/protocol'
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

import { refreshSeries, useSeriesHome } from './api'
import { plural, slug } from './format'

export function NewSeriesDialog({
  open,
  onOpenChange,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
}) {
  const select = useSeriesHome((state) => state.select)
  const [title, setTitle] = useState('')
  const [id, setId] = useState('')
  const [idEdited, setIdEdited] = useState(false)
  const [copyFrom, setCopyFrom] = useState<SeriesImport | null>(null)
  const [busy, setBusy] = useState(false)
  const shownId = idEdited ? id : slug(title) || (copyFrom?.series ?? '')

  const reset = () => {
    setTitle('')
    setId('')
    setIdEdited(false)
    setCopyFrom(null)
  }

  const pickFile = async () => {
    setBusy(true)
    try {
      const picked = await call(commands.pickSeriesFile)
      if (!picked) return
      setCopyFrom(picked)
      // The prototype's ID keeps the harness's run folders and labels under the same name.
      if (!idEdited) {
        setId(picked.series)
        setIdEdited(true)
      }
      if (!title.trim() && picked.title) setTitle(picked.title)
    } finally {
      setBusy(false)
    }
  }

  const create = async (event: FormEvent) => {
    event.preventDefault()
    if (!title.trim() || !shownId || busy) return
    setBusy(true)
    try {
      const created = await call(commands.createSeries, title, shownId, copyFrom?.path ?? null)
      await refreshSeries(created)
      select(created)
      reset()
      onOpenChange(false)
    } finally {
      setBusy(false)
    }
  }

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (busy) return
        if (!next) reset()
        onOpenChange(next)
      }}
    >
      <DialogContent className='grid-cols-1 gap-4 p-5 sm:max-w-md'>
        <DialogHeader>
          <DialogTitle className='text-[15px]'>New series</DialogTitle>
          <DialogDescription className='text-[11px]'>
            A folder for the series: its characters and terms, its notes, and each chapter&apos;s
            Koharu project.
          </DialogDescription>
        </DialogHeader>

        <form
          id='new-series'
          className='grid grid-cols-1 gap-3'
          onSubmit={(event) => void create(event).catch(() => undefined)}
        >
          <label className='grid grid-cols-1 gap-1.5 text-[11px] font-medium'>
            Title
            <Input
              value={title}
              onChange={(event) => setTitle(event.target.value)}
              placeholder='Example Series'
              autoComplete='off'
              autoFocus
              disabled={busy}
              className='h-9 text-[12px]'
            />
          </label>
          <label className='grid grid-cols-1 gap-1.5 text-[11px] font-medium'>
            Short name
            <Input
              value={shownId}
              onChange={(event) => {
                setId(event.target.value)
                setIdEdited(true)
              }}
              placeholder='example-series'
              autoComplete='off'
              spellCheck={false}
              disabled={busy}
              className='h-9 font-mono text-[12px]'
            />
            <span className='text-[10px] font-normal text-muted-foreground'>
              The folder&apos;s name, and the series&apos; ID: letters, digits, hyphens, underscores
              and dots.
            </span>
          </label>

          <div className='grid grid-cols-1 gap-1.5 text-[11px] font-medium'>
            Characters and terms
            {copyFrom ? (
              <div className='flex items-center gap-2 rounded-lg border border-border/80 bg-muted/40 px-2.5 py-2'>
                <FileJson className='size-4 shrink-0 text-muted-foreground' />
                <span className='min-w-0 flex-1'>
                  <span className='block truncate font-medium'>Copied from {copyFrom.series}</span>
                  <span
                    className='block truncate text-[10px] font-normal text-muted-foreground'
                    title={copyFrom.path}
                  >
                    {plural(copyFrom.characters, 'character')}, {plural(copyFrom.terms, 'term')} ·{' '}
                    {copyFrom.path}
                  </span>
                </span>
                <Button
                  type='button'
                  variant='ghost'
                  size='icon-xs'
                  aria-label='Start with none'
                  onClick={() => setCopyFrom(null)}
                  disabled={busy}
                >
                  <X />
                </Button>
              </div>
            ) : (
              <div className='flex items-center gap-2'>
                <Button
                  type='button'
                  variant='outline'
                  size='sm'
                  className='text-[11px]'
                  onClick={() => void pickFile().catch(() => undefined)}
                  disabled={busy}
                >
                  <FileJson />
                  Copy from a series.json…
                </Button>
                <span className='text-[10px] font-normal text-muted-foreground'>
                  or start with none
                </span>
              </div>
            )}
          </div>
        </form>

        <DialogFooter className='-mx-5 -mb-5 px-5'>
          <Button
            type='button'
            variant='outline'
            onClick={() => {
              reset()
              onOpenChange(false)
            }}
            disabled={busy}
          >
            Cancel
          </Button>
          <Button type='submit' form='new-series' disabled={!title.trim() || !shownId || busy}>
            Create series
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
