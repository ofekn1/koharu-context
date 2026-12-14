'use client'

// Fork: a linked series' site chapters on the series home, as the gallery mockups' chosen design
// (C2b) has them. One quiet line at the end of the chapter list counts the site's chapters after
// the series' last one, and drops them down in place: each checked, with its guessed ID to edit,
// then added one at a time in ID order. Gaps before the last chapter never count as more.

import { useQuery } from '@tanstack/react-query'
import { openUrl } from '@tauri-apps/plugin-opener'
import { ChevronDown, ChevronRight, LoaderCircle, RotateCw } from 'lucide-react'
import { useEffect, useMemo, useState } from 'react'

import { call } from '@/lib/backend'
import { commands, type Series } from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import { Checkbox } from '@koharu/ui/components/checkbox'
import { Input } from '@koharu/ui/components/input'
import { cn } from '@koharu/ui/lib/utils'

import { errorText, plural } from '../series/format'
import { RobotCheck } from './RobotCheck'
import {
  compareIds,
  dismissAdding,
  droppedDown,
  dropsDown,
  missingChapters,
  retryAdding,
  startAdding,
  stopAdding,
  useSiteAdding,
  useSiteChapters,
  type AddRow,
  type MissingChapter,
} from './sites'

const line = 'text-[11px] text-muted-foreground'
const link = 'underline underline-offset-2 hover:text-foreground disabled:opacity-50'

export function SiteChapters({
  series,
  title,
  site,
}: {
  series: Series
  title: string
  /** The site's name from the series list, until the site answers with its own. */
  site: string | null
}) {
  const url = series.site_url ?? null
  const listing = useSiteChapters(url)
  const job = useSiteAdding((state) => state.jobs[series.series])
  const [open, setOpen] = useState(() => dropsDown(series.series))
  useEffect(() => droppedDown(series.series), [series.series])
  const name = listing.data?.site ?? site ?? 'the site'

  // While this home shows, the progress is here rather than in a toast.
  useEffect(() => {
    useSiteAdding.setState({ watching: series.series })
    return () => {
      if (useSiteAdding.getState().watching === series.series)
        useSiteAdding.setState({ watching: null })
    }
  }, [series.series])

  const missing = useMemo(
    () => (listing.data?.kind === 'listed' ? missingChapters(series, listing.data.chapters) : null),
    [series, listing.data],
  )

  if (!url) return null
  const checkAgain = (
    <button
      type='button'
      className={link}
      onClick={() => void listing.refetch()}
      disabled={listing.isFetching}
    >
      Check again
    </button>
  )

  if (job) return <Progress series={series.series} rows={job.rows} stopping={job.stopping} />

  if (listing.data?.kind === 'robotCheck' && !listing.isFetching) {
    return (
      <RobotCheck
        site={name}
        url={url}
        onClosed={() => void listing.refetch()}
        className='mt-3 flex h-5 items-center px-1'
      />
    )
  }

  if (!missing) {
    return (
      <p className={cn(line, 'mt-3 flex h-5 items-center gap-1.5 px-1')}>
        {listing.isError ? (
          <>
            {name} didn&apos;t answer. Your chapters are fine. {checkAgain}
          </>
        ) : (
          <>
            <LoaderCircle className='size-3 animate-spin' /> Checking {name}…
          </>
        )}
      </p>
    )
  }

  const { more, earlier } = missing
  const locked = more.filter((chapter) => chapter.locked).length
  const free = more.length - locked
  const toggle = (
    <button
      type='button'
      className='flex items-center gap-1 hover:text-foreground'
      onClick={() => setOpen((current) => !current)}
      aria-expanded={open}
    >
      {open ? <ChevronDown className='size-3' /> : <ChevronRight className='size-3' />}
      {more.length
        ? free
          ? `${free} more on ${name}${locked ? `, and ${locked} locked` : ''}`
          : `${locked} more on ${name}, locked`
        : `Nothing new on ${name} · ${earlier.length} earlier ${earlier.length === 1 ? "one isn't" : "ones aren't"} in the series`}
    </button>
  )

  return (
    <div className='mt-3'>
      <p className={cn(line, 'flex h-5 items-center gap-1.5 px-1')}>
        {more.length || earlier.length ? (
          toggle
        ) : (
          <>
            Nothing new on {name} · {checkAgain}
          </>
        )}
      </p>
      {open && (more.length > 0 || earlier.length > 0) && (
        <Picker
          key={listing.dataUpdatedAt}
          series={series}
          title={title}
          site={name}
          url={url}
          more={more}
          earlier={earlier}
          checked={listing.dataUpdatedAt}
          checking={listing.isFetching}
          onCheckAgain={() => void listing.refetch()}
        />
      )}
    </div>
  )
}

type Pick = { on: boolean; id: string }

function Picker({
  series,
  title,
  site,
  url,
  more,
  earlier,
  checked,
  checking,
  onCheckAgain,
}: {
  series: Series
  title: string
  site: string
  url: string
  more: MissingChapter[]
  earlier: MissingChapter[]
  checked: number
  checking: boolean
  onCheckAgain: () => void
}) {
  // By address: checked by default, but not the locked ones or the earlier gaps.
  const [picks, setPicks] = useState<Record<string, Pick>>(() =>
    Object.fromEntries([
      ...more.map((chapter) => [chapter.url, { on: !chapter.locked, id: chapter.guessed }]),
      ...earlier.map((chapter) => [chapter.url, { on: false, id: chapter.guessed }]),
    ]),
  )
  const [showEarlier, setShowEarlier] = useState(more.length === 0)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const sites = useQuery({
    queryKey: ['gallery', 'sites'],
    queryFn: () => call(commands.listSites),
  })
  const signIn = sites.data?.find((listed) => listed.name === site && listed.signIn)

  const rows = [...more, ...(showEarlier ? earlier : [])]
  const chosen = rows.filter((chapter) => picks[chapter.url]?.on && !chapter.locked)
  const taken = new Set((series.chapters ?? []).map((chapter) => chapter.id.toLowerCase()))
  const counts = new Map<string, number>()
  for (const chapter of chosen) {
    const id = picks[chapter.url].id.trim().toLowerCase()
    counts.set(id, (counts.get(id) ?? 0) + 1)
  }
  const clash = (chapter: MissingChapter) => {
    const id = picks[chapter.url]?.id.trim().toLowerCase() ?? ''
    return picks[chapter.url]?.on && (id === '' || taken.has(id) || (counts.get(id) ?? 0) > 1)
  }
  const blocked = chosen.some(clash)

  const set = (chapter: string, update: Partial<Pick>) =>
    setPicks((current) => ({ ...current, [chapter]: { ...current[chapter], ...update } }))

  const add = async () => {
    const adding = chosen
      .map((chapter) => ({
        url: chapter.url,
        id: picks[chapter.url].id.trim(),
        title: chapter.title,
      }))
      .sort((left, right) => compareIds(left.id, right.id))
    setBusy(true)
    setError(null)
    try {
      // Every ID is checked before anything is made.
      await commands.checkSiteChapters(
        series.series,
        adding.map(({ url: address, id }) => ({ url: address, id })),
      )
      startAdding(series.series, title, adding)
    } catch (failed) {
      setError(errorText(failed))
      setBusy(false)
    }
  }

  const row = (chapter: MissingChapter) => {
    const pick = picks[chapter.url]
    return (
      <li
        key={chapter.url}
        className={cn(
          'flex items-center gap-3 border-b border-border/40 px-4 py-1.5 text-[11px] last:border-b-0',
          chapter.locked && 'text-muted-foreground',
        )}
      >
        <Checkbox
          aria-label={`Add ${chapter.title}`}
          checked={pick.on && !chapter.locked}
          onCheckedChange={(on) => set(chapter.url, { on })}
          disabled={chapter.locked || busy}
        />
        <span className='grid w-28 shrink-0 gap-0.5'>
          <Input
            value={pick.id}
            onChange={(event) => set(chapter.url, { id: event.target.value })}
            aria-label={`ID for ${chapter.title}`}
            aria-invalid={clash(chapter) || undefined}
            autoComplete='off'
            spellCheck={false}
            disabled={chapter.locked || busy}
            className='h-6 border-border/50 bg-transparent px-1.5 font-mono text-[11px]'
          />
        </span>
        <span className='min-w-0 flex-1'>
          <span className='block truncate'>{chapter.title}</span>
          {chapter.reason && !chapter.locked && (
            <span className='block text-[10px] text-muted-foreground'>
              guessed: {chapter.reason}
            </span>
          )}
        </span>
        <span className='shrink-0 text-[10px] text-muted-foreground'>
          {chapter.locked ? (
            <>
              Locked
              {signIn && (
                <>
                  {' · '}
                  <button
                    type='button'
                    className={link}
                    onClick={() =>
                      void call(commands.signInSite, signIn.id)
                        .then(onCheckAgain)
                        .catch(() => undefined)
                    }
                  >
                    Sign in
                  </button>
                </>
              )}
            </>
          ) : (
            'Free'
          )}
        </span>
      </li>
    )
  }

  return (
    <div className='mt-1 overflow-hidden rounded-xl border border-border/60'>
      <ul aria-label={`${site}'s chapters not in the series`}>{more.map(row)}</ul>
      {earlier.length > 0 && (
        <>
          <button
            type='button'
            className={cn(line, 'flex w-full items-center gap-1 px-4 py-1.5 hover:text-foreground')}
            onClick={() => setShowEarlier((current) => !current)}
            aria-expanded={showEarlier}
          >
            {showEarlier ? <ChevronDown className='size-3' /> : <ChevronRight className='size-3' />}
            {earlier.length} earlier {earlier.length === 1 ? "one isn't" : "ones aren't"} in the
            series
          </button>
          {showEarlier && (
            <ul aria-label='Earlier chapters not in the series'>{earlier.map(row)}</ul>
          )}
        </>
      )}
      <div className='flex items-center gap-3 border-t border-border/60 px-4 py-2'>
        <button
          type='button'
          className={cn(line, link)}
          onClick={() => void openUrl(url).catch(() => undefined)}
        >
          Open on the site
        </button>
        <span className={cn(line, 'ml-auto')}>
          Checked <Ago at={checked} /> ·{' '}
          <button type='button' className={link} onClick={onCheckAgain} disabled={checking || busy}>
            Check again
          </button>
        </span>
        <Button
          size='sm'
          className='text-[11px]'
          onClick={() => void add()}
          disabled={chosen.length === 0 || blocked || busy}
        >
          {busy && <LoaderCircle className='animate-spin' />}
          Add {plural(chosen.length, 'chapter')}
        </Button>
      </div>
      {(error || blocked) && (
        <p className='border-t border-border/60 px-4 py-1.5 text-[10px] text-destructive'>
          {error ?? 'Each checked chapter needs an ID of its own that the series doesn’t have.'}
        </p>
      )}
    </div>
  )
}

/** How long ago `at` was, kept current while it shows. */
function Ago({ at }: { at: number }) {
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 30_000)
    return () => window.clearInterval(timer)
  }, [])
  const minutes = Math.floor((now - at) / 60_000)
  return <>{minutes < 1 ? 'just now' : `${minutes} min ago`}</>
}

/** The rows being added, in place of the site's: one at a time, page N of M. */
function Progress({
  series,
  rows,
  stopping,
}: {
  series: string
  rows: AddRow[]
  stopping: boolean
}) {
  const running = rows.some((row) => row.state !== 'failed')
  return (
    <div className='mt-3 overflow-hidden rounded-xl border border-border/60'>
      <ul aria-label='Chapters being added'>
        {rows.map((row) => (
          <li
            key={row.url}
            className='flex items-center gap-3 border-b border-border/40 px-4 py-1.5 text-[11px] last:border-b-0'
          >
            {row.state === 'adding' ? (
              <LoaderCircle className='size-3.5 shrink-0 animate-spin text-primary' />
            ) : (
              <span className='size-3.5 shrink-0' />
            )}
            <span className='w-28 shrink-0 font-mono'>{row.id}</span>
            <span className='min-w-0 flex-1 truncate'>{row.title}</span>
            <span
              className={cn(
                'shrink-0 text-[10px] text-muted-foreground tabular-nums',
                row.state === 'failed' && 'max-w-[50%] truncate text-destructive',
              )}
              title={row.error ?? undefined}
            >
              {row.state === 'failed'
                ? row.error
                : row.state === 'adding'
                  ? row.pages
                    ? `page ${row.pages.done} of ${row.pages.total}${row.left ? ` · ${row.left}` : ''}`
                    : 'Starting…'
                  : 'Waiting'}
            </span>
            {row.state === 'failed' && (
              <>
                <Button
                  size='sm'
                  variant='outline'
                  className='h-6 text-[10px]'
                  onClick={() => retryAdding(series, row.url)}
                >
                  <RotateCw />
                  Try again
                </Button>
                {!running && (
                  <button
                    type='button'
                    className={cn(line, link, 'text-[10px]')}
                    onClick={() => dismissAdding(series, row.url)}
                  >
                    Leave it
                  </button>
                )}
              </>
            )}
          </li>
        ))}
      </ul>
      {running && (
        <div className='flex justify-end border-t border-border/60 px-4 py-2'>
          <Button
            size='sm'
            variant='outline'
            className='text-[11px]'
            onClick={() => stopAdding(series)}
            disabled={stopping}
          >
            {stopping ? 'Stopping after this one…' : 'Stop after this one'}
          </Button>
        </div>
      )}
    </div>
  )
}
