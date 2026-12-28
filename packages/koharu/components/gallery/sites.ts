'use client'

// Fork: a series' site chapters, shared by the series home and Add chapter's From a site. The
// site's list is kept five minutes, as upstream keeps it, so moving around the app doesn't ask the
// site again. Adding several runs here, outside the series home, so leaving the page doesn't stop
// it: the progress then carries on as a toast.

import { useQueries, useQuery } from '@tanstack/react-query'
import { Channel } from '@tauri-apps/api/core'
import { create } from 'zustand'

import {
  commands,
  type Series,
  type SeriesSummary,
  type SiteChapter,
  type SitePages,
} from '@koharu/bridge/protocol'
import { toast } from '@koharu/ui/components/toast'

import { refreshSeries } from '../series/api'
import { errorText, nextChapterId } from '../series/format'

export const siteChaptersKey = (url: string) => ['gallery', 'site-chapters', url] as const

/** The query for the site's chapters at `url`, shared by every place that lists them. */
export function siteChaptersQuery(url: string | null) {
  return {
    queryKey: siteChaptersKey(url ?? ''),
    // Not `call`: each place says what went wrong itself, so it isn't a toast as well.
    queryFn: () => commands.listSiteChapters(url ?? ''),
    enabled: url !== null && url !== '',
    retry: false,
    staleTime: 5 * 60 * 1000,
  }
}

export function useSiteChapters(url: string | null) {
  return useQuery(siteChaptersQuery(url))
}

/** `url` written as Koharu writes every site address, so a listed one matches a saved one. */
export function sameAddress(url: string): string {
  try {
    return new URL(url.trim()).href
  } catch {
    return url.trim()
  }
}

/** A title as two sites' are compared: its letters and digits alone, since they space and punctuate
 * the same title differently and mix full-width letters with plain ones. */
function titleKey(title: string | null | undefined): string {
  return (title ?? '')
    .normalize('NFKC')
    .toLowerCase()
    .replace(/[^\p{L}\p{M}\p{N}]/gu, '')
}

/** The series in Koharu titled `title`, or that its own site titles so, as its title in Koharu is
 * often the English one. The sites are asked only when no title in Koharu matches, and the gallery's
 * first page has mostly asked them already. Only a suggestion, as two series can share a title. */
export function useSameTitle(
  list: SeriesSummary[],
  title: string | null,
): SeriesSummary | undefined {
  const key = titleKey(title)
  const others = key ? list.filter((entry) => !entry.error) : []
  const known = others.find((entry) => titleKey(entry.title) === key)
  const urls = known
    ? []
    : [...new Set(others.flatMap((entry) => (entry.site_url ? [entry.site_url] : [])))]
  const sites = useQueries({ queries: urls.map((url) => siteChaptersQuery(url)) })
  if (known) return known
  const same = urls.find((_, index) => {
    const listed = sites[index]?.data
    return listed?.kind === 'listed' && titleKey(listed.title) === key
  })
  return same === undefined ? undefined : others.find((entry) => entry.site_url === same)
}

/** The series whose home opens next with its site chapters dropped down, as a series the gallery
 * just made does. */
let droppingDown: string | null = null

export function dropDownNext(series: string): void {
  droppingDown = series
}

/** Whether the series' home opens dropped down; `done` once it has. */
export const dropsDown = (series: string) => droppingDown === series
export function droppedDown(series: string): void {
  if (droppingDown === series) droppingDown = null
}

const ids = new Intl.Collator('en', { numeric: true, sensitivity: 'base' })

/** Chapter IDs in the series home's order, so ch9 comes before ch10 and ch16 before ch16.5. */
export function compareIds(left: string, right: string): number {
  return ids.compare(left, right)
}

/** The ID for a chapter with no number right after `previous`: ch01 is followed by ch01.5, and a
 * part counts up, so ch01.5 by ch01.6 and ch01.9 by ch01.10, which `compareIds` puts after it. */
function following(previous: string): string {
  const [whole, part] = previous.split('.')
  return part === undefined ? `${previous}.5` : `${whole}.${Number(part) + 1}`
}

/** A site chapter the series doesn't have, with the ID it would be added as. */
export type MissingChapter = SiteChapter & {
  guessed: string
  /** Why the ID is a guess, when the site's title doesn't give it. */
  reason: string | null
}

/** The site's chapters the series doesn't have, matched by each chapter's site address. `more`
 * are after the series' last chapter; `earlier` are gaps before it, which never count as more. */
export function missingChapters(
  series: Series,
  chapters: SiteChapter[],
): { more: MissingChapter[]; earlier: MissingChapter[] } {
  const inSeries = new Map(
    (series.chapters ?? []).flatMap((chapter) =>
      chapter.site_url ? [[chapter.site_url, chapter.id] as const] : [],
    ),
  )
  const last = (series.chapters ?? [])
    .map((chapter) => chapter.id)
    .sort(compareIds)
    .at(-1)
  // With chapters matched by address, the site's order says what comes after them; with none,
  // the IDs its titles give do.
  const lastMatched = chapters.findLastIndex((chapter) => inSeries.has(chapter.url))
  const more: MissingChapter[] = []
  const earlier: MissingChapter[] = []
  let previous: string | null = null
  chapters.forEach((chapter, index) => {
    const added = inSeries.get(chapter.url)
    if (added) {
      previous = added
      return
    }
    const reason = chapter.id
      ? null
      : previous
        ? `no number, so it follows ${previous}`
        : 'no number, so it follows the series'
    const guessed = chapter.id || (previous ? following(previous) : nextChapterId(series))
    previous = guessed
    const missing = { ...chapter, guessed, reason }
    const after =
      lastMatched >= 0
        ? index > lastMatched
        : last === undefined || !chapter.id || compareIds(chapter.id, last) > 0
    ;(after ? more : earlier).push(missing)
  })
  return { more, earlier }
}

/** A chapter download's time left, from the time its pages have taken so far, for each page count
 * the download sends. Nothing until two pages are in, so the wait for the first doesn't stand for
 * every page, and nothing once the last is in. */
export function pageTimer(): (progress: SitePages) => string | null {
  let started: number | null = null
  return ({ done, total }) => {
    const now = Date.now()
    started ??= now
    if (done < 2 || done >= total) return null
    const left = ((now - started) / done) * (total - done)
    return left < 60_000 ? 'under a minute left' : `about ${Math.round(left / 60_000)} min left`
  }
}

export type AddRow = {
  url: string
  id: string
  title: string
  state: 'waiting' | 'adding' | 'failed'
  pages: SitePages | null
  /** The time left in its download, from `pageTimer`, while one is under way. */
  left: string | null
  error: string | null
}

type Job = {
  /** The series' title, for the toast. */
  title: string
  rows: AddRow[]
  running: boolean
  stopping: boolean
}

type AddingState = {
  jobs: Record<string, Job>
  /** The series whose home is showing, which then shows the progress itself. */
  watching: string | null
}

export const useSiteAdding = create<AddingState>(() => ({ jobs: {}, watching: null }))

function setJob(series: string, update: (job: Job) => Job | null): void {
  useSiteAdding.setState((state) => {
    const job = state.jobs[series]
    if (!job) return state
    const jobs = { ...state.jobs }
    const next = update(job)
    if (next) jobs[series] = next
    else delete jobs[series]
    return { jobs }
  })
}

function setRow(series: string, url: string, update: Partial<AddRow>): void {
  setJob(series, (job) => ({
    ...job,
    rows: job.rows.map((row) => (row.url === url ? { ...row, ...update } : row)),
  }))
}

/** The toasts of series being added to while their home isn't showing, by series. */
const toasts = new Map<string, string>()

function report(series: string, title: string, description: string, done = false): void {
  const shown = toasts.get(series)
  if (done) {
    if (shown) toast.close(shown)
    toasts.delete(series)
    if (shown || useSiteAdding.getState().watching !== series) {
      toast.add({ type: 'success', title: `Added chapters to ${title}`, description })
    }
    return
  }
  if (useSiteAdding.getState().watching === series) {
    if (shown) toast.close(shown)
    toasts.delete(series)
    return
  }
  if (shown) toast.update(shown, { description })
  else
    toasts.set(
      series,
      toast.add({ type: 'loading', title: `Adding chapters to ${title}`, description, timeout: 0 }),
    )
}

/** Adds the job's waiting rows one at a time, in the order given. A chapter is made only once all
 * its pages are in; one that fails stays with its error and the rest go on. */
async function run(series: string): Promise<void> {
  const started = useSiteAdding.getState().jobs[series]
  if (!started || started.running) return
  setJob(series, (job) => ({ ...job, running: true }))
  let added = 0
  for (;;) {
    const job = useSiteAdding.getState().jobs[series]
    const row = job?.rows.find((listed) => listed.state === 'waiting')
    if (!job || !row || job.stopping) break
    setRow(series, row.url, { state: 'adding', pages: null, left: null, error: null })
    report(series, job.title, `${row.id}…`)
    const pages = new Channel<SitePages>()
    const timer = pageTimer()
    pages.onmessage = (progress) => {
      const left = timer(progress)
      setRow(series, row.url, { pages: progress, left })
      report(
        series,
        job.title,
        `${row.id}, page ${progress.done} of ${progress.total}${left ? `, ${left}` : ''}`,
      )
    }
    try {
      await commands.addSiteChapter(series, row.id, row.title, row.url, null, false, pages)
      added += 1
      // Made, it joins the chapter list and leaves the job.
      setJob(series, (current) => ({
        ...current,
        rows: current.rows.filter((listed) => listed.url !== row.url),
      }))
      await refreshSeries(series)
    } catch (error) {
      setRow(series, row.url, { state: 'failed', error: errorText(error) })
    }
  }
  const job = useSiteAdding.getState().jobs[series]
  const failed = job?.rows.filter((row) => row.state === 'failed') ?? []
  if (job) report(series, job.title, summary(added, failed.length), true)
  // A stopped job's waiting rows go back to the site's list; failed ones stay to try again.
  setJob(series, (current) =>
    failed.length ? { ...current, rows: failed, running: false, stopping: false } : null,
  )
}

function summary(added: number, failed: number): string {
  const chapters = (count: number) => `${count} chapter${count === 1 ? '' : 's'}`
  return failed ? `${chapters(added)} added, ${failed} didn't download.` : `${chapters(added)}.`
}

/** Starts adding `rows`, already checked, in ID order. */
export function startAdding(
  series: string,
  title: string,
  rows: { url: string; id: string; title: string }[],
): void {
  const sorted = [...rows].sort((left, right) => compareIds(left.id, right.id))
  useSiteAdding.setState((state) => ({
    jobs: {
      ...state.jobs,
      [series]: {
        title,
        running: false,
        stopping: false,
        rows: sorted.map((row) => ({
          ...row,
          state: 'waiting',
          pages: null,
          left: null,
          error: null,
        })),
      },
    },
  }))
  void run(series)
}

/** Tries a failed chapter again, after any still waiting. */
export function retryAdding(series: string, url: string): void {
  setRow(series, url, { state: 'waiting', left: null, error: null })
  void run(series)
}

/** Drops a failed chapter from the job, back to the site's list. */
export function dismissAdding(series: string, url: string): void {
  setJob(series, (job) => {
    const rows = job.rows.filter((row) => row.url !== url)
    return rows.length ? { ...job, rows } : null
  })
}

/** Stops once the chapter being added is in. */
export function stopAdding(series: string): void {
  setJob(series, (job) => ({ ...job, stopping: true }))
}
