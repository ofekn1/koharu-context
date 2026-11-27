'use client'

// Fork: linking a series to its page on a site, from the series home's ⋯ menu, as the gallery
// mockups' chosen design has it. A pasted series link lists the site's chapters, and the dialog
// shows how the series' chapters match them, by address or else by the number in the site's
// titles, before Link. Removing the link asks first, and leaves each chapter its address.

import { LoaderCircle } from 'lucide-react'
import { useEffect, useState, type ClipboardEvent, type KeyboardEvent } from 'react'

import { call } from '@/lib/backend'
import { commands, type Series, type SiteChapter, type SiteMatch } from '@koharu/bridge/protocol'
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

import { refreshSeries } from '../series/api'
import { errorText } from '../series/format'
import { RobotCheck } from './RobotCheck'
import { compareIds, useSiteChapters } from './sites'

/** Each of the series' chapters the site has: by its saved address, else by the site title's
 * number. */
function match(series: Series, chapters: SiteChapter[]): (SiteMatch & { title: string })[] {
  const urls = new Set(chapters.map((chapter) => chapter.url))
  const used = new Set<string>()
  const matched: (SiteMatch & { title: string })[] = []
  const own = [...(series.chapters ?? [])].sort((left, right) => compareIds(left.id, right.id))
  for (const chapter of own) {
    if (chapter.site_url && urls.has(chapter.site_url)) used.add(chapter.site_url)
  }
  for (const chapter of own) {
    const found =
      chapter.site_url && urls.has(chapter.site_url)
        ? chapters.find((listed) => listed.url === chapter.site_url)
        : chapters.find(
            (listed) =>
              !used.has(listed.url) && listed.id && compareIds(listed.id, chapter.id) === 0,
          )
    if (!found) continue
    used.add(found.url)
    matched.push({ chapter: chapter.id, url: found.url, title: found.title })
  }
  return matched
}

export function LinkSiteDialog({
  series,
  url = '',
  open,
  onOpenChange,
}: {
  series: Series
  /** The site's page to start with, as the gallery's Link to a series you have gives it. */
  url?: string
  open: boolean
  onOpenChange: (open: boolean) => void
}) {
  const [typed, setTyped] = useState('')
  const [asked, setAsked] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const listing = useSiteChapters(asked)

  useEffect(() => {
    if (!open) return
    setTyped(url)
    setAsked(url)
    setError(null)
  }, [open, url])

  const listed = listing.data?.kind === 'listed' ? listing.data : undefined
  const usable = listed?.series ? listed : null
  const matched = usable ? match(series, usable.chapters) : []
  const total = series.chapters?.length ?? 0
  const changing = Boolean(series.site_url)

  const ask = (text: string) => setAsked(text.trim())
  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key !== 'Enter') return
    event.preventDefault()
    ask(typed)
  }
  const onPaste = (event: ClipboardEvent<HTMLInputElement>) => {
    const text = event.clipboardData.getData('text')
    if (text) ask(text)
  }

  const link = async () => {
    if (!usable || busy) return
    setBusy(true)
    setError(null)
    try {
      await commands.linkSeriesSite(
        series.series,
        asked,
        matched.map(({ chapter, url }) => ({ chapter, url })),
      )
      await refreshSeries(series.series)
      onOpenChange(false)
    } catch (failed) {
      setError(errorText(failed))
    } finally {
      setBusy(false)
    }
  }

  return (
    <Dialog open={open} onOpenChange={(next) => !busy && onOpenChange(next)}>
      <DialogContent className='grid-cols-1 gap-4 p-5 sm:max-w-lg'>
        <DialogHeader>
          <DialogTitle className='text-[15px]'>
            {changing ? 'Change the site link' : 'Link to a site'}
          </DialogTitle>
          <DialogDescription className='text-[11px]'>
            Paste the series&apos; page on a manga site. The series home then lists the site&apos;s
            chapters you haven&apos;t added.
          </DialogDescription>
        </DialogHeader>
        <Input
          value={typed}
          onChange={(event) => setTyped(event.target.value)}
          onKeyDown={onKeyDown}
          onPaste={onPaste}
          onBlur={() => ask(typed)}
          placeholder="The series' link on the site"
          aria-label="The series' link"
          autoComplete='off'
          spellCheck={false}
          disabled={busy}
          className='h-9 text-[12px]'
        />
        {listing.isFetching && !listed && (
          <p className='flex items-center gap-2 text-[11px] text-muted-foreground'>
            <LoaderCircle className='size-3.5 animate-spin' />
            Asking the site…
          </p>
        )}
        {listing.isError && (
          <p className='text-[11px] text-destructive'>{errorText(listing.error)}</p>
        )}
        {listing.data?.kind === 'robotCheck' && !listing.isFetching && (
          <RobotCheck
            site={listing.data.site}
            url={asked}
            onClosed={() => void listing.refetch()}
          />
        )}
        {listed && !listed.series && (
          <p className='text-[11px] text-destructive'>
            That&apos;s a chapter&apos;s page, and {listed.site} lists no series there. Paste the
            series&apos; page.
          </p>
        )}
        {usable && (
          <div className='grid gap-2'>
            <p className='text-[11px]'>
              {usable.site} lists {usable.chapters.length} chapters.{' '}
              {total === 0
                ? 'The series has none yet.'
                : `${matched.length} of your ${total} match them.`}
            </p>
            {matched.length > 0 && (
              <ul className='max-h-56 overflow-y-auto rounded-md border border-border/80'>
                {matched.map((matchedChapter) => (
                  <li
                    key={matchedChapter.chapter}
                    className='flex gap-3 border-b border-border/40 px-2.5 py-1.5 text-[11px] last:border-b-0'
                  >
                    <span className='w-20 shrink-0 font-mono'>{matchedChapter.chapter}</span>
                    <span className='min-w-0 flex-1 truncate text-muted-foreground'>
                      {matchedChapter.title}
                    </span>
                  </li>
                ))}
              </ul>
            )}
            {total > matched.length && (
              <p className='text-[10px] text-muted-foreground'>
                Chapters that don&apos;t match stay as they are, and the site&apos;s chapters after
                your last one are listed to add.
              </p>
            )}
          </div>
        )}
        {error && <p className='text-[11px] text-destructive'>{error}</p>}
        <DialogFooter className='-mx-5 -mb-5 px-5'>
          <Button
            type='button'
            variant='outline'
            onClick={() => onOpenChange(false)}
            disabled={busy}
          >
            Cancel
          </Button>
          <Button type='button' onClick={() => void link()} disabled={!usable || busy}>
            {busy && <LoaderCircle className='animate-spin' />}
            Link
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

/** Asks before removing the series' site link. */
export function UnlinkSiteDialog({
  series,
  site,
  open,
  onOpenChange,
}: {
  series: Series
  site: string
  open: boolean
  onOpenChange: (open: boolean) => void
}) {
  const [busy, setBusy] = useState(false)
  const unlink = async () => {
    setBusy(true)
    try {
      await call(commands.linkSeriesSite, series.series, null, [])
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
      <DialogContent className='grid-cols-1 gap-4 p-5 sm:max-w-md'>
        <DialogHeader>
          <DialogTitle className='text-[15px]'>Remove the link to {site}?</DialogTitle>
          <DialogDescription className='text-[11px]'>
            The series home stops listing {site}&apos;s chapters. Each chapter keeps its own site
            address, so linking again matches them.
          </DialogDescription>
        </DialogHeader>
        <DialogFooter className='-mx-5 -mb-5 px-5'>
          <Button
            type='button'
            variant='outline'
            onClick={() => onOpenChange(false)}
            disabled={busy}
          >
            Cancel
          </Button>
          <Button type='button' variant='destructive' onClick={() => void unlink()} disabled={busy}>
            Remove the link
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
