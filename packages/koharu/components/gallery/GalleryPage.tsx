'use client'

// Fork: the gallery page, opened from the Gallery row at the top of the series list, as the gallery
// mockups' chosen design (A) has it. One search over every site, which also takes a pasted series
// or chapter link; a site filter; Your series, which is the series linked to a site and nothing kept
// apart from series.json; and each site's lists. A site's series page offers New series from this,
// or names the series it already is in Koharu. Upstream's is `components/start/Gallery.tsx` at
// 4d261936, on its start screen with a shelf in the window's storage; its rows, its See all list
// and its covers read through each site's reader are kept, the rest follows the mockups.

import { useInfiniteQuery, useQueries, useQuery, type UseQueryResult } from '@tanstack/react-query'
import { openUrl } from '@tauri-apps/plugin-opener'
import {
  ArrowLeft,
  ChevronRight,
  Library,
  Link2,
  LoaderCircle,
  Lock,
  Plus,
  Search,
} from 'lucide-react'
import { useEffect, useMemo, useRef, useState, type FormEvent } from 'react'
import { create } from 'zustand'

import {
  commands,
  type Catalog,
  type Listing,
  type SeriesLink,
  type SeriesSummary,
  type Site,
  type SiteChapters,
} from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@koharu/ui/components/dropdown-menu'
import { Input } from '@koharu/ui/components/input'
import { NativeSelect, NativeSelectOption } from '@koharu/ui/components/native-select'
import { ScrollArea } from '@koharu/ui/components/scroll-area'
import { cn } from '@koharu/ui/lib/utils'

import { useSeries, useSeriesHome, useSeriesList } from '../series/api'
import { Cover } from '../series/Cover'
import { errorText, plural } from '../series/format'
import { LinkSiteDialog } from './LinkSiteDialog'
import { NewSiteSeriesDialog } from './NewSiteSeriesDialog'
import { RobotCheck } from './RobotCheck'
import {
  compareIds,
  missingChapters,
  sameAddress,
  siteChaptersQuery,
  startAdding,
  useSameTitle,
  useSiteChapters,
  type MissingChapter,
} from './sites'

const sitesKey = ['gallery', 'sites'] as const
/** A site's lists are kept five minutes, as upstream keeps them, so coming back or searching again
 * doesn't ask it again. */
const kept = { staleTime: 5 * 60_000, gcTime: 15 * 60_000, retry: false } as const

const quiet = 'text-[11px] text-muted-foreground'
const link = 'underline underline-offset-2 hover:text-foreground disabled:opacity-50'

/** A list a row shows: a site's search, or one of its lists. */
type Shown = { site: Site; catalog: Catalog | null }

type PageState = {
  draft: string
  /** The search asked, empty while the lists show. */
  query: string
  /** A site's ID, or `all`. */
  site: string
  /** A list shown whole, after See all. */
  expanded: Shown | null
  /** The site address of the series page showing. */
  opened: string | null
}

// Kept outside the page, so opening a series home and coming back finds the gallery as it was.
const usePage = create<PageState>(() => ({
  draft: '',
  query: '',
  site: 'all',
  expanded: null,
  opened: null,
}))

const catalogNames: Record<Catalog, string> = {
  popular: 'Popular',
  latest: 'Latest',
  ongoing: 'Ongoing',
}

function listing(shown: Shown, query: string, next: string | null): Promise<Listing> {
  return shown.catalog
    ? commands.browseSite(shown.site.id, shown.catalog, next)
    : commands.searchSite(shown.site.id, query, next)
}

function firstPageKey(shown: Shown, query: string) {
  return [
    'gallery',
    'listing',
    shown.site.id,
    shown.catalog ?? 'search',
    shown.catalog ? '' : query,
  ] as const
}

/** The series in Koharu linked to the site's series at `url`, whose chapters may be `chapters`:
 * a series linked at a chapter's page is found by that chapter. */
function inKoharu(
  list: SeriesSummary[],
  url: string,
  chapters: string[] = [],
): SeriesSummary | undefined {
  const address = sameAddress(url)
  return list.find((entry) => {
    if (!entry.site_url || entry.error) return false
    const linked = sameAddress(entry.site_url)
    return linked === address || chapters.includes(linked)
  })
}

export function GalleryPage() {
  const { draft, query, site, expanded, opened } = usePage()
  const sites = useQuery({ queryKey: sitesKey, queryFn: () => commands.listSites() }).data ?? []
  const shownSites = site === 'all' ? sites : sites.filter((each) => each.id === site)

  const submit = (event: FormEvent) => {
    event.preventDefault()
    const text = draft.trim()
    if (!text) return
    // A pasted link opens its series page: a chapter's shows the series it's in.
    if (/^https?:\/\//i.test(text) && URL.canParse(text))
      usePage.setState({ opened: text, expanded: null })
    else usePage.setState({ query: text, opened: null, expanded: null })
  }

  return (
    <div className='flex size-full min-h-0 flex-col'>
      <form
        className='flex shrink-0 items-center gap-2 border-b border-border/70 px-6 py-3'
        onSubmit={submit}
      >
        <div className='relative min-w-0 flex-1'>
          <Search className='pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground' />
          <Input
            value={draft}
            onChange={(event) => {
              const text = event.target.value
              usePage.setState(text.trim() ? { draft: text } : { draft: text, query: '' })
            }}
            placeholder='Search every site, or paste a link to a series or a chapter'
            aria-label='Search the sites'
            autoComplete='off'
            spellCheck={false}
            className='h-9 pl-8 text-[12px]'
          />
        </div>
        <NativeSelect
          value={site}
          onChange={(event) => usePage.setState({ site: event.target.value, expanded: null })}
          aria-label='Sites'
          className='w-44 text-[12px]'
        >
          <NativeSelectOption value='all'>Every site</NativeSelectOption>
          {sites.map((each) => (
            <NativeSelectOption key={each.id} value={each.id}>
              {each.name}
            </NativeSelectOption>
          ))}
        </NativeSelect>
      </form>

      {opened ? (
        <SitePage key={opened} url={opened} onBack={() => usePage.setState({ opened: null })} />
      ) : expanded ? (
        <FullList
          key={firstPageKey(expanded, query).join('/')}
          shown={expanded}
          query={query}
          onBack={() => usePage.setState({ expanded: null })}
        />
      ) : (
        <ScrollArea className='min-h-0 flex-1' viewportClassName='pb-6'>
          {query ? (
            <Rows
              key={query}
              shown={shownSites.map((each) => ({ site: each, catalog: null }))}
              query={query}
            />
          ) : (
            <>
              <YourSeries site={site === 'all' ? null : site} sites={sites} />
              <Rows
                shown={shownSites.flatMap((each) =>
                  each.catalogs.map((catalog) => ({ site: each, catalog })),
                )}
                query=''
              />
            </>
          )}
        </ScrollArea>
      )}
    </div>
  )
}

/** The series linked to a site. Each card opens its series home. */
function YourSeries({ site, sites }: { site: string | null; sites: Site[] }) {
  const list = useSeriesList().data ?? []
  const name = site ? sites.find((each) => each.id === site)?.name : null
  const linked = list.filter(
    (entry) => entry.site_url && !entry.error && (!name || entry.site === name),
  )
  if (!linked.length) return null
  return (
    <Row title='Your series'>
      {linked.map((entry) => (
        <YourSeriesCard key={entry.id} entry={entry} />
      ))}
    </Row>
  )
}

function YourSeriesCard({ entry }: { entry: SeriesSummary }) {
  const select = useSeriesHome((state) => state.select)
  const overview = useSeries(entry.id).data
  const listing = useSiteChapters(entry.site_url)
  const last = overview?.chapters
    .map((chapter) => chapter.id)
    .sort(compareIds)
    .at(-1)
  const more =
    overview && listing.data?.kind === 'listed'
      ? missingChapters(overview.series, listing.data.chapters).more.length
      : 0
  return (
    <li className='w-[112px] shrink-0'>
      <button
        type='button'
        className='block w-full rounded-md text-left outline-none focus-visible:ring-2 focus-visible:ring-ring'
        onClick={() => select(entry.id)}
        title={entry.title}
      >
        <Cover id={entry.id} title={entry.title} version={entry.cover} className='w-full' />
        <span className='latin-ellipsis mt-1.5 line-clamp-2 text-[11px] leading-[14px] font-medium'>
          {entry.title}
        </span>
        <span className='mt-0.5 block truncate text-[10px] text-muted-foreground'>
          {entry.site}
          {last && ` · ${last}`}
        </span>
        {more > 0 && (
          <span className='block truncate text-[10px] text-muted-foreground'>
            {more} more on the site
          </span>
        )}
      </button>
    </li>
  )
}

/** A row for each list that answered with series, as each answers. One quiet line at the end
 * says which sites found nothing, didn't answer, or are still being asked. */
function Rows({ shown, query }: { shown: Shown[]; query: string }) {
  const pages = useQueries({
    queries: shown.map((each) => ({
      queryKey: firstPageKey(each, query),
      queryFn: () => listing(each, query, null),
      ...kept,
    })),
  })
  const list = useSeriesList().data ?? []
  const rows = shown.flatMap((each, index) => {
    const page = pages[index]?.data
    return page && page.series.length > 0 ? [{ each, page }] : []
  })
  return (
    <>
      {rows.map(({ each, page }) => (
        <Row
          key={`${each.site.id}/${each.catalog ?? 'search'}`}
          title={each.site.name}
          detail={each.catalog ? catalogNames[each.catalog] : undefined}
          onSeeAll={page.next ? () => usePage.setState({ expanded: each }) : undefined}
        >
          {page.series.map((series) => (
            <Card key={series.url} series={series} list={list} />
          ))}
        </Row>
      ))}
      <Asked shown={shown} pages={pages} searching={query !== ''} found={rows.length} />
    </>
  )
}

/** The quiet line after the rows. */
function Asked({
  shown,
  pages,
  searching,
  found,
}: {
  shown: Shown[]
  pages: UseQueryResult<Listing>[]
  searching: boolean
  found: number
}) {
  const names = (wanted: (page: UseQueryResult<Listing>) => boolean) => [
    ...new Set(shown.filter((_, index) => wanted(pages[index])).map((each) => each.site.name)),
  ]
  const asking = names((page) => page.isPending || page.isFetching)
  const failed = names((page) => page.isError && !page.isFetching)
  const empty = names((page) => page.data?.series.length === 0)
  if (!shown.length) return null
  const parts: string[] = []
  if (searching && empty.length) parts.push(`Nothing on ${empty.join(', ')}`)
  if (failed.length) parts.push(`${failed.join(', ')} didn't answer`)
  if (!parts.length && !asking.length && found === 0)
    parts.push(searching ? 'No site found anything' : 'No site listed anything')
  const checkAgain = () =>
    pages.forEach((page) => {
      if (page.isError) void page.refetch()
    })
  return (
    <p className={cn(quiet, 'flex flex-wrap items-center gap-x-1.5 gap-y-1 px-6 pt-5')}>
      {asking.length > 0 && (
        <span className='flex items-center gap-1.5'>
          <LoaderCircle className='size-3 animate-spin' />
          Asking {plural(asking.length, 'more site')}…
        </span>
      )}
      {asking.length > 0 && parts.length > 0 && <span>·</span>}
      {parts.join(' · ')}
      {failed.length > 0 && (
        <>
          {' · '}
          <button type='button' className={link} onClick={checkAgain}>
            Check again
          </button>
        </>
      )}
    </p>
  )
}

function Row({
  title,
  detail,
  onSeeAll,
  children,
}: {
  title: string
  detail?: string
  onSeeAll?: () => void
  children: React.ReactNode
}) {
  return (
    <section className='pt-5'>
      <header className='flex h-7 items-center gap-2 px-6'>
        <h3 className='truncate text-[12px] font-semibold'>{title}</h3>
        {detail && <span className='shrink-0 text-[10px] text-muted-foreground'>{detail}</span>}
        {onSeeAll && (
          <Button
            size='sm'
            variant='ghost'
            className='ml-auto h-7 shrink-0 gap-0.5 px-2 text-[10px] text-muted-foreground hover:text-foreground'
            onClick={onSeeAll}
          >
            See all
            <ChevronRight className='size-3' />
          </Button>
        )}
      </header>
      <ScrollArea orientation='horizontal' viewportClassName='px-6 pt-1.5 pb-3'>
        <ul aria-label={detail ? `${title} ${detail}` : title} className='flex w-max gap-3'>
          {children}
        </ul>
      </ScrollArea>
    </section>
  )
}

/** One page after another of a site's search or list, loaded as the end comes into view. */
function FullList({ shown, query, onBack }: { shown: Shown; query: string; onBack: () => void }) {
  const list = useSeriesList().data ?? []
  const pages = useInfiniteQuery({
    queryKey: ['gallery', 'listing-all', ...firstPageKey(shown, query)],
    // A page that fails ends the list.
    queryFn: ({ pageParam }) =>
      listing(shown, query, pageParam).catch((): Listing => ({ series: [], next: null })),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.next,
    ...kept,
  })
  const end = useRef<HTMLDivElement>(null)
  const { hasNextPage, isFetchingNextPage, fetchNextPage } = pages
  useEffect(() => {
    const target = end.current
    if (!target || !hasNextPage || isFetchingNextPage) return
    const observer = new IntersectionObserver(([entry]) => {
      if (entry?.isIntersecting) void fetchNextPage()
    })
    observer.observe(target)
    return () => observer.disconnect()
  }, [hasNextPage, isFetchingNextPage, fetchNextPage])
  // Pages can overlap, so each series stays where the site first listed it.
  const series = useMemo(() => {
    const seen = new Map<string, SeriesLink>()
    for (const page of pages.data?.pages ?? []) {
      for (const each of page.series) if (!seen.has(each.url)) seen.set(each.url, each)
    }
    return [...seen.values()]
  }, [pages.data])
  return (
    <>
      <header className='flex shrink-0 items-center gap-2 px-6 pt-4 pb-2'>
        <BackButton onBack={onBack} />
        <h2 className='truncate text-[13px] font-semibold'>{shown.site.name}</h2>
        <span className='truncate text-[11px] text-muted-foreground'>
          {shown.catalog ? catalogNames[shown.catalog] : query}
        </span>
      </header>
      <ScrollArea className='min-h-0 flex-1' viewportClassName='px-6 pb-4'>
        <ul
          aria-label={shown.site.name}
          className='grid grid-cols-[repeat(auto-fill,minmax(112px,1fr))] gap-x-3 gap-y-4'
        >
          {series.map((each) => (
            <Card key={each.url} series={each} list={list} grid />
          ))}
        </ul>
        <div ref={end} className='flex h-10 items-center justify-center'>
          {pages.isFetching && (
            <LoaderCircle className='size-3.5 animate-spin text-muted-foreground' />
          )}
        </div>
      </ScrollArea>
    </>
  )
}

function BackButton({ onBack }: { onBack: () => void }) {
  return (
    <Button
      size='icon-sm'
      variant='ghost'
      className='size-7 shrink-0 text-muted-foreground hover:text-foreground'
      aria-label='Back'
      title='Back'
      onClick={onBack}
    >
      <ArrowLeft className='size-3.5' />
    </Button>
  )
}

/** A site's series: its cover and title. One already in Koharu is marked so and opens its home,
 * never its site page with New series again. */
function Card({
  series,
  list,
  grid = false,
}: {
  series: SeriesLink
  list: SeriesSummary[]
  grid?: boolean
}) {
  const select = useSeriesHome((state) => state.select)
  const owner = inKoharu(list, series.url)
  return (
    <li className={cn('relative min-w-0', grid ? 'w-auto' : 'w-[112px] shrink-0')}>
      <button
        type='button'
        className='block w-full rounded-md text-left outline-none focus-visible:ring-2 focus-visible:ring-ring'
        onClick={() => (owner ? select(owner.id) : usePage.setState({ opened: series.url }))}
        title={owner ? `In Koharu as ${owner.title}` : undefined}
      >
        <SiteCover series={series.url} url={series.cover} className='aspect-[2/3] w-full' />
        <span className='mt-1.5 line-clamp-2 text-[11px] leading-[14px]'>{series.title}</span>
      </button>
      {owner && (
        <span className='pointer-events-none absolute top-1 left-1 rounded bg-background/90 px-1 py-px text-[9px] font-medium text-foreground'>
          In Koharu
        </span>
      )}
    </li>
  )
}

/** A site's cover, read through its site's reader once it comes into view, as sites refuse it to
 * the main window's page and a row has many. One that doesn't come is left blank. */
function SiteCover({
  series,
  url,
  className,
}: {
  series: string
  url: string | null | undefined
  className?: string
}) {
  const element = useRef<HTMLSpanElement>(null)
  const [seen, setSeen] = useState(false)
  useEffect(() => {
    const target = element.current
    if (!target || seen) return
    const observer = new IntersectionObserver(([entry]) => {
      if (entry?.isIntersecting) setSeen(true)
    })
    observer.observe(target)
    return () => observer.disconnect()
  }, [seen])
  const bytes = useQuery({
    queryKey: ['gallery', 'cover', series, url],
    queryFn: async () =>
      url ? new Uint8Array(await commands.getSiteCover(series, url)).buffer.slice(0) : null,
    enabled: seen && Boolean(url),
    staleTime: Number.POSITIVE_INFINITY,
    retry: false,
  }).data
  const [source, setSource] = useState<string | null>(null)
  useEffect(() => {
    if (!bytes) return
    const objectUrl = URL.createObjectURL(new Blob([bytes]))
    setSource(objectUrl)
    return () => URL.revokeObjectURL(objectUrl)
  }, [bytes])
  return (
    <span
      ref={element}
      className={cn(
        'grid shrink-0 place-items-center overflow-hidden rounded-md bg-muted ring-1 ring-border/70',
        className,
      )}
    >
      {source ? (
        // eslint-disable-next-line @next/next/no-img-element
        <img src={source} alt='' className='size-full object-cover' draggable={false} />
      ) : (
        <Library className='size-4 text-muted-foreground' />
      )}
    </span>
  )
}

/** A site's series page: its cover, title and chapters in the site's order. A series not in
 * Koharu offers New series from this and Link to a series you have, and says so when one you have
 * has its title, as from another site; one that is names it, and a pasted chapter it hasn't got
 * can be added to it. */
function SitePage({ url, onBack }: { url: string; onBack: () => void }) {
  const listing = useSiteChapters(url)
  const list = useSeriesList().data ?? []
  const listed = listing.data?.kind === 'listed' ? listing.data : null
  const owner = listed
    ? inKoharu(
        list,
        url,
        listed.chapters.map((chapter) => chapter.url),
      )
    : undefined
  // A site that lists no series at a chapter's page: the chapter is found among the chapters of
  // the series linked to that site, whose page then shows with it picked out.
  const alone = listed && !listed.series ? listed : null
  const host = URL.canParse(url) ? new URL(url).host : ''
  const candidates = alone
    ? list.filter(
        (entry) =>
          !entry.error &&
          entry.site_url &&
          URL.canParse(entry.site_url) &&
          new URL(entry.site_url).host === host,
      )
    : []
  const theirs = useQueries({
    queries: candidates.map((entry) => siteChaptersQuery(entry.site_url)),
  })
  const found = alone
    ? candidates.flatMap((entry, index) => {
        const data = theirs[index]?.data
        return data?.kind === 'listed' &&
          data.chapters.some((chapter) => chapter.url === alone.chapters[0]?.url)
          ? [{ entry, listed: { ...data, pasted: alone.chapters[0]?.url ?? null } }]
          : []
      })[0]
    : undefined
  const finding = alone !== null && !found && theirs.some((query) => query.isPending)

  return (
    <ScrollArea className='min-h-0 flex-1'>
      {/* The series home's frame, so a site's series opens at the size it has once added. */}
      <div className='mx-auto w-full max-w-[1040px] px-8 py-5'>
        <BackButton onBack={onBack} />
        {listing.isPending ? (
          <p className={cn(quiet, 'mt-4 flex items-center gap-1.5')}>
            <LoaderCircle className='size-3 animate-spin' /> Asking the site…
          </p>
        ) : listing.isError ? (
          <p className={cn(quiet, 'mt-4')}>
            {errorText(listing.error)} ·{' '}
            <button
              type='button'
              className={link}
              onClick={() => void listing.refetch()}
              disabled={listing.isFetching}
            >
              Check again
            </button>
          </p>
        ) : listing.data.kind === 'robotCheck' ? (
          <RobotCheck
            site={listing.data.site}
            url={url}
            onClosed={() => void listing.refetch()}
            className='mt-4'
          />
        ) : found && found.entry.site_url ? (
          <Listed url={found.entry.site_url} listed={found.listed} owner={found.entry} />
        ) : finding ? (
          <p className={cn(quiet, 'mt-4 flex items-center gap-1.5')}>
            <LoaderCircle className='size-3 animate-spin' /> Looking for the chapter in your series…
          </p>
        ) : listed ? (
          <Listed url={url} listed={listed} owner={owner} />
        ) : null}
      </div>
    </ScrollArea>
  )
}

function Listed({
  url,
  listed,
  owner,
}: {
  url: string
  listed: SiteChapters
  owner: SeriesSummary | undefined
}) {
  const select = useSeriesHome((state) => state.select)
  const list = useSeriesList().data ?? []
  const ownerSeries = useSeries(owner?.id ?? null).data?.series
  const [making, setMaking] = useState(false)
  const [linking, setLinking] = useState<string | null>(null)
  const [adding, setAdding] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const linkingSeries = useSeries(linking).data?.series
  const alike = useSameTitle(list, !owner && listed.series ? listed.title : null)

  const locked = listed.chapters.filter((chapter) => chapter.locked).length
  const title = listed.title ?? listed.chapters[0]?.title ?? listed.site
  const inSeries = new Map(
    (ownerSeries?.chapters ?? []).flatMap((chapter) =>
      chapter.site_url ? [[chapter.site_url, chapter.id] as const] : [],
    ),
  )
  const missing = ownerSeries ? missingChapters(ownerSeries, listed.chapters) : null
  const pasted: MissingChapter | undefined = [
    ...(missing?.more ?? []),
    ...(missing?.earlier ?? []),
  ].find((chapter) => chapter.url === listed.pasted)

  const addPasted = async () => {
    if (!owner || !pasted) return
    setAdding(true)
    setError(null)
    try {
      await commands.checkSiteChapters(owner.id, [{ id: pasted.guessed, url: pasted.url }])
      startAdding(owner.id, owner.title, [
        { url: pasted.url, id: pasted.guessed, title: pasted.title },
      ])
      // Its home shows the chapter coming in.
      select(owner.id)
    } catch (failed) {
      setError(errorText(failed))
      setAdding(false)
    }
  }

  return (
    <>
      <header className='mt-3 flex gap-6'>
        <SiteCover series={url} url={listed.cover} className='aspect-[2/3] w-[150px]' />
        <div className='flex min-w-0 flex-1 flex-col'>
          <h1 className='text-[24px] font-semibold tracking-[-0.03em] text-balance'>{title}</h1>
          <p className={cn(quiet, 'mt-1')}>
            {listed.site} · {plural(listed.chapters.length, 'chapter')}
            {locked > 0 && `, ${locked} locked`} ·{' '}
            <button
              type='button'
              className={link}
              onClick={() => void openUrl(url).catch(() => undefined)}
            >
              Open on the site
            </button>
          </p>
          <div className='mt-auto flex flex-wrap items-center gap-2 pt-4'>
            {owner ? (
              <>
                <span className='text-[12px]'>In Koharu as {owner.title}</span>
                <Button
                  size='sm'
                  variant='outline'
                  className='text-[11px]'
                  onClick={() => select(owner.id)}
                >
                  Open {owner.title}
                </Button>
              </>
            ) : listed.series ? (
              <>
                <Button
                  size='sm'
                  variant={alike ? 'outline' : 'default'}
                  className='text-[11px]'
                  onClick={() => setMaking(true)}
                >
                  <Plus />
                  New series from this
                </Button>
                {list.some((entry) => !entry.error) && (
                  <DropdownMenu>
                    <DropdownMenuTrigger
                      render={<Button size='sm' variant='outline' className='text-[11px]' />}
                    >
                      <Link2 />
                      Link to a series you have…
                    </DropdownMenuTrigger>
                    <DropdownMenuContent align='start' className='max-h-72 min-w-48'>
                      {list
                        .filter((entry) => !entry.error)
                        .map((entry) => (
                          <DropdownMenuItem
                            key={entry.id}
                            className='text-[11px]'
                            onClick={() => setLinking(entry.id)}
                          >
                            {entry.title}
                            {entry.site && (
                              <span className='ml-auto pl-3 text-[10px] text-muted-foreground'>
                                {entry.site}
                              </span>
                            )}
                          </DropdownMenuItem>
                        ))}
                    </DropdownMenuContent>
                  </DropdownMenu>
                )}
              </>
            ) : (
              <span className={quiet}>
                {listed.site} lists no series at this chapter&apos;s page. Paste the series&apos;
                page to make one.
              </span>
            )}
          </div>
        </div>
      </header>

      {error && <p className='mt-3 text-[11px] text-destructive'>{error}</p>}

      {alike && (
        <div
          role='status'
          className='mt-5 flex flex-wrap items-center gap-x-3.5 gap-y-2.5 rounded-lg border border-primary/25 bg-primary/[0.07] px-3.5 py-3'
        >
          <Cover id={alike.id} title={alike.title} version={alike.cover} className='w-9 rounded' />
          {/* Under this width the buttons go below, so the series' name isn't cut short. */}
          <div className='min-w-0 flex-[1_1_22rem]'>
            <p className='truncate text-[12px] font-semibold'>
              You may have this already: {alike.title}
            </p>
            <p className={quiet}>
              Same title{alike.site && ` on ${alike.site}`}, with{' '}
              {plural(alike.chapters, 'chapter')} in Koharu.
            </p>
          </div>
          <div className='ml-auto flex shrink-0 items-center gap-2'>
            <Button
              size='sm'
              variant='outline'
              className='text-[11px]'
              onClick={() => select(alike.id)}
            >
              Open it
            </Button>
            <Button
              size='sm'
              variant='outline'
              className='text-[11px]'
              onClick={() => setLinking(alike.id)}
            >
              {alike.site_url ? 'Switch its site…' : 'Link it to this site…'}
            </Button>
          </div>
        </div>
      )}

      <ul aria-label={title} className='mt-6 grid border-t border-border/60'>
        {listed.chapters.map((chapter, index) => {
          const added = inSeries.get(chapter.url)
          const isPasted = chapter.url === listed.pasted
          return (
            <li
              key={`${chapter.url}-${index}`}
              className={cn(
                'flex min-h-9 items-center gap-3 border-b border-border/40 px-2 py-1.5 text-[11px]',
                isPasted && 'bg-primary/[0.07]',
                chapter.locked && 'text-muted-foreground',
              )}
            >
              <span className='min-w-0 flex-1 truncate'>{chapter.title}</span>
              {added ? (
                <span className='shrink-0 text-[10px] text-muted-foreground'>
                  In the series as {added}
                </span>
              ) : isPasted && owner && pasted && !chapter.locked ? (
                <Button
                  size='xs'
                  className='shrink-0 text-[10px]'
                  disabled={adding}
                  onClick={() => void addPasted()}
                >
                  {adding && <LoaderCircle className='animate-spin' />}
                  Add to {owner.title} as {pasted.guessed}
                </Button>
              ) : chapter.locked ? (
                <span className='flex shrink-0 items-center gap-1 text-[10px]'>
                  <Lock className='size-3' /> Locked
                </span>
              ) : (
                <span className='shrink-0 text-[10px] text-muted-foreground'>Free</span>
              )}
            </li>
          )
        })}
      </ul>

      <NewSiteSeriesDialog url={url} listed={listed} open={making} onOpenChange={setMaking} />
      {linkingSeries && (
        <LinkSiteDialog
          series={linkingSeries}
          url={url}
          open={linking !== null}
          onOpenChange={(open) => !open && setLinking(null)}
        />
      )}
    </>
  )
}
