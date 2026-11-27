'use client'

// Fork: the gallery's New series from this, as the gallery mockups' chosen design has it. The
// site's title, its cover and the site link come filled in; a checked box adds the site's first
// free chapter too. Made, the series home opens with the site's chapters dropped down.

import { LoaderCircle } from 'lucide-react'
import { useEffect, useState, type FormEvent } from 'react'

import { call } from '@/lib/backend'
import { commands, type SiteChapters } from '@koharu/bridge/protocol'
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

import { refreshSeries, useSeriesHome } from '../series/api'
import { slug } from '../series/format'
import { dropDownNext, startAdding } from './sites'

export function NewSiteSeriesDialog({
  url,
  listed,
  open,
  onOpenChange,
}: {
  /** The series' page on the site. */
  url: string
  listed: SiteChapters
  open: boolean
  onOpenChange: (open: boolean) => void
}) {
  const select = useSeriesHome((state) => state.select)
  const [title, setTitle] = useState('')
  const [id, setId] = useState('')
  const [idEdited, setIdEdited] = useState(false)
  const [addFirst, setAddFirst] = useState(true)
  const [busy, setBusy] = useState(false)
  const shownId = idEdited ? id : slug(title)
  const first = listed.chapters.find((chapter) => !chapter.locked)
  const firstId = first?.id || 'ch01'

  useEffect(() => {
    if (!open) return
    setTitle(listed.title ?? '')
    setId('')
    setIdEdited(false)
    setAddFirst(first !== undefined)
    // Filled in each time it opens, not while it's being typed in.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open])

  const make = async (event: FormEvent) => {
    event.preventDefault()
    if (!title.trim() || !shownId || busy) return
    setBusy(true)
    try {
      const made = await call(commands.createSiteSeries, title, shownId, url, listed.cover)
      await refreshSeries(made)
      if (addFirst && first) {
        startAdding(made, title.trim(), [{ url: first.url, id: firstId, title: first.title }])
      }
      dropDownNext(made)
      select(made)
      onOpenChange(false)
    } catch {
      // The error toast says why.
    } finally {
      setBusy(false)
    }
  }

  return (
    <Dialog open={open} onOpenChange={(next) => !busy && onOpenChange(next)}>
      <DialogContent className='grid-cols-1 gap-4 p-5 sm:max-w-md'>
        <DialogHeader>
          <DialogTitle className='text-[15px]'>New series from {listed.site}</DialogTitle>
          <DialogDescription className='text-[11px]'>
            A series folder linked to this page on {listed.site}, with its cover. Its home then
            lists the site&apos;s chapters to add.
          </DialogDescription>
        </DialogHeader>

        <form id='new-site-series' className='grid grid-cols-1 gap-3' onSubmit={make}>
          <label className='grid grid-cols-1 gap-1.5 text-[11px] font-medium'>
            Title
            <Input
              value={title}
              onChange={(event) => setTitle(event.target.value)}
              autoComplete='off'
              autoFocus
              disabled={busy}
              className='h-9 text-[12px]'
            />
            <span className='text-[10px] font-normal text-muted-foreground'>
              The site&apos;s title. Type the English one if you have it.
            </span>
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
          {first && (
            <label className='flex items-center gap-2 text-[11px]'>
              <Checkbox
                checked={addFirst}
                onCheckedChange={(on) => setAddFirst(on === true)}
                disabled={busy}
              />
              <span className='min-w-0 truncate'>
                Add {first.title} as {firstId}
              </span>
            </label>
          )}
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
          <Button type='submit' form='new-site-series' disabled={!title.trim() || !shownId || busy}>
            {busy && <LoaderCircle className='animate-spin' />}
            Make the series
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
