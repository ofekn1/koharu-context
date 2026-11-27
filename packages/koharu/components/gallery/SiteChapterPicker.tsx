'use client'

// Fork: Add chapter's From a site. It lists a site's chapters for the series, from the series' site
// or a pasted link, and picks one, as the gallery mockups' chosen design has it: chapters already
// in the series and Locked ones show but can't be picked, and a series with no site is offered a
// link to this one.

import { Globe, LoaderCircle } from 'lucide-react'
import {
  useEffect,
  useMemo,
  useRef,
  useState,
  type ClipboardEvent,
  type KeyboardEvent,
} from 'react'

import { type Series, type SiteChapter } from '@koharu/bridge/protocol'
import { Input } from '@koharu/ui/components/input'
import { cn } from '@koharu/ui/lib/utils'

import { errorText } from '../series/format'
import { RobotCheck } from './RobotCheck'
import { useSiteChapters } from './sites'

export type SitePick = {
  /** The site's name. */
  site: string
  chapter: SiteChapter
  /** The series' page on the site, to link the series to once the chapter is in. */
  link: string | null
}

/** The chapter to start on: the pasted one, else the first after the last one in the series. */
function first(
  chapters: SiteChapter[],
  pasted: string | null,
  added: (chapter: SiteChapter) => string | undefined,
): SiteChapter | null {
  const pickable = (chapter: SiteChapter) => !chapter.locked && !added(chapter)
  const asked = chapters.find((chapter) => chapter.url === pasted)
  if (asked) return pickable(asked) ? asked : null
  const last = chapters.findLastIndex((chapter) => added(chapter))
  return chapters.slice(last + 1).find(pickable) ?? null
}

export function SiteChapterPicker({
  series,
  disabled,
  onPick,
}: {
  series: Series
  disabled: boolean
  onPick: (pick: SitePick | null) => void
}) {
  const saved = series.site_url ?? null
  // The address asked, which changes only on a paste, Enter or leaving the field, not per key.
  const [asked, setAsked] = useState(saved ?? '')
  const [typed, setTyped] = useState('')
  const [pasting, setPasting] = useState(!saved)
  const [linking, setLinking] = useState(true)
  const [picked, setPicked] = useState<string | null>(null)
  const pickedRow = useRef<HTMLLIElement>(null)

  const listing = useSiteChapters(asked)
  const listed = listing.data?.kind === 'listed' ? listing.data : undefined

  // The site's list is kept for a while, so which of its chapters the series has is the series'.
  const inSeries = useMemo(
    () =>
      new Map(
        (series.chapters ?? []).flatMap((chapter) =>
          chapter.site_url ? [[chapter.site_url, chapter.id] as const] : [],
        ),
      ),
    [series],
  )
  const added = (chapter: SiteChapter) => inSeries.get(chapter.url)

  // A new list starts on its first pick, which the dialog then fills the ID and title from.
  useEffect(() => {
    const start = listed
      ? first(listed.chapters, listed.pasted, (chapter) => inSeries.get(chapter.url))
      : null
    setPicked(start?.url ?? null)
  }, [listed, inSeries])

  const chapter = listed?.chapters.find((listedChapter) => listedChapter.url === picked) ?? null
  const link = !saved && linking && listed?.series ? asked : null
  useEffect(() => {
    onPick(listed && chapter ? { site: listed.site, chapter, link } : null)
    // `onPick` is the dialog's setter, so only what's picked matters.
    // eslint-disable-next-line react/exhaustive-deps
  }, [listed, chapter, link])

  useEffect(() => {
    pickedRow.current?.scrollIntoView({ block: 'nearest' })
  }, [picked])

  const ask = (text: string) => setAsked(text.trim())
  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    // Enter asks the site, rather than submitting the dialog.
    if (event.key !== 'Enter') return
    event.preventDefault()
    ask(typed)
  }
  const onPaste = (event: ClipboardEvent<HTMLInputElement>) => {
    const text = event.clipboardData.getData('text')
    if (text) ask(text)
  }

  const pasted = listed?.chapters.find((listedChapter) => listedChapter.url === listed.pasted)
  const locked = listed?.chapters.some((listedChapter) => listedChapter.locked) ?? false

  return (
    <div className='grid gap-2'>
      {pasting ? (
        <Input
          value={typed}
          onChange={(event) => setTyped(event.target.value)}
          onKeyDown={onKeyDown}
          onPaste={onPaste}
          onBlur={() => ask(typed)}
          placeholder="Paste the series' or a chapter's link"
          aria-label='Series or chapter link'
          autoComplete='off'
          spellCheck={false}
          disabled={disabled}
          className={cn(
            'h-9 text-[12px]',
            pasted && added(pasted) && 'border-destructive/70 focus-visible:border-destructive',
          )}
        />
      ) : (
        <p className='text-[10px] text-muted-foreground'>
          The series&apos; site ·{' '}
          <button
            type='button'
            className='underline underline-offset-2 hover:text-foreground'
            onClick={() => setPasting(true)}
            disabled={disabled}
          >
            paste another link
          </button>
        </p>
      )}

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
        <RobotCheck site={listing.data.site} url={asked} onClosed={() => void listing.refetch()} />
      )}
      {pasted && added(pasted) && (
        <p className='text-[11px] text-destructive'>
          This is {added(pasted)} ({pasted.title}), already in the series.
        </p>
      )}

      {listed && (
        <>
          <p className='flex items-center gap-1.5 text-[11px] font-medium'>
            <Globe className='size-3.5 text-muted-foreground' />
            From {listed.site}
          </p>
          <ul
            role='radiogroup'
            aria-label={`${listed.site}'s chapters`}
            className='max-h-56 overflow-y-auto rounded-md border border-border/80'
          >
            {listed.chapters.map((listedChapter) => {
              const pickable = !listedChapter.locked && !added(listedChapter)
              const on = listedChapter.url === picked
              return (
                <li
                  key={listedChapter.url}
                  ref={on ? pickedRow : undefined}
                  className={cn(
                    'border-b border-border/40 text-[11px] last:border-b-0',
                    on && 'bg-primary/[0.08]',
                    !pickable && 'text-muted-foreground',
                  )}
                >
                  <label
                    className={cn(
                      'flex items-center gap-2.5 px-2.5 py-1.5',
                      pickable && 'cursor-pointer',
                    )}
                  >
                    <input
                      type='radio'
                      name='site-chapter'
                      checked={on}
                      onChange={() => setPicked(listedChapter.url)}
                      disabled={disabled || !pickable}
                      className={cn('accent-primary', added(listedChapter) && 'invisible')}
                    />
                    <span className={cn('min-w-0 flex-1 truncate', on && 'font-medium')}>
                      {listedChapter.title}
                    </span>
                    <span className='shrink-0 text-[10px] text-muted-foreground'>
                      {added(listedChapter)
                        ? `${added(listedChapter)} · in the series`
                        : listedChapter.locked
                          ? 'Locked'
                          : 'Free'}
                    </span>
                  </label>
                </li>
              )
            })}
          </ul>
          {locked && (
            <p className='text-[10px] text-muted-foreground'>
              Locked chapters are paid or not yet free. If your {listed.site} account has one, sign
              in to {listed.site} in Settings → Gallery.
            </p>
          )}
          {!saved && listed.series && (
            <label className='flex items-center gap-2 text-[11px]'>
              <input
                type='checkbox'
                checked={linking}
                onChange={(event) => setLinking(event.target.checked)}
                disabled={disabled}
                className='accent-primary'
              />
              Link the series to this site
            </label>
          )}
        </>
      )}
    </div>
  )
}
