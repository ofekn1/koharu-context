'use client'

import {
  AlertTriangle,
  ArchiveRestore,
  ArrowLeft,
  FolderOpen,
  Library,
  LoaderCircle,
  Plus,
  Search,
  Settings,
  Volume2,
} from 'lucide-react'
import { useEffect, useState } from 'react'

import { ResizeEdge } from '@/components/controls/ResizeEdge'
import { useSizes } from '@/components/controls/sizes'
import { GalleryPage } from '@/components/gallery/GalleryPage'
import { gallery } from '@/components/gallery/GalleryPreferences'
import { useFeature } from '@/components/preferences/features'
import { StartView } from '@/components/start/StartView'
import { call } from '@/lib/backend'
import { useKoharuStore } from '@/lib/store'
import { commands } from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import { ScrollArea } from '@koharu/ui/components/scroll-area'
import { cn } from '@koharu/ui/lib/utils'

import { refreshSeries, useSeriesHome, useSeriesList } from './api'
import { Cover } from './Cover'
import { plural } from './format'
import { NewSeriesDialog } from './NewSeriesDialog'
import { SeriesView } from './SeriesView'
import { SfxEditor } from './SfxEditor'
import { UnsavedDot } from './UnsavedClose'

/** The fork's start page: the series and their chapters. Upstream's project list is one click away. */
export function SeriesHome() {
  const projects = useSeriesHome((state) => state.projects)
  const showProjects = useSeriesHome((state) => state.showProjects)

  if (projects) {
    return (
      <>
        <div className='flex h-10 shrink-0 items-center gap-3 border-b border-border/70 bg-[var(--surface-canvas)] px-4'>
          <Button
            variant='ghost'
            size='sm'
            className='text-[11px]'
            onClick={() => showProjects(false)}
          >
            <ArrowLeft />
            Series
          </Button>
          <span className='text-[10px] text-muted-foreground'>Projects outside any series</span>
        </div>
        <StartView />
      </>
    )
  }

  return <SeriesBrowser />
}

/** The series list's width, and the least the page beside it keeps, in pixels. */
const LIST = { narrowest: 200, width: 264, widest: 480, page: 560 }

/** The series list at the width the user dragged it to, and the page beside it. Apart from what's
 * in them, so a drag redraws only the widths. */
function HomeColumns({ children }: { children: React.ReactNode }) {
  const list = useSizes((sizes) => sizes.series) ?? LIST.width
  return (
    <main
      className='grid min-h-0 flex-1 overflow-hidden bg-[var(--surface-canvas)]'
      style={{
        gridTemplateColumns: `clamp(${LIST.narrowest}px, ${list}px, 100% - ${LIST.page}px) minmax(0, 1fr)`,
      }}
    >
      {children}
    </main>
  )
}

function SeriesBrowser() {
  const list = useSeriesList()
  const galleryOn = useFeature(gallery)
  const selected = useSeriesHome((state) => state.selected)
  const select = useSeriesHome((state) => state.select)
  const showProjects = useSeriesHome((state) => state.showProjects)
  const sfx = useSeriesHome((state) => state.sfx)
  const showSfx = useSeriesHome((state) => state.showSfx)
  const galleryShown = useSeriesHome((state) => state.gallery) && galleryOn
  const showGallery = useSeriesHome((state) => state.showGallery)
  const setSettingsOpen = useKoharuStore((state) => state.setSettingsOpen)
  const [creating, setCreating] = useState(false)
  const [restoring, setRestoring] = useState(false)
  const series = list.data ?? []

  const restore = async () => {
    setRestoring(true)
    try {
      const id = await call(commands.restoreSeries)
      if (!id) return
      await refreshSeries()
      select(id)
    } catch {
      // The error toast says why; nothing was written.
    } finally {
      setRestoring(false)
    }
  }
  const current = series.find((entry) => entry.id === selected && !entry.error)

  // Select the first series when none is, or the remembered one is gone.
  useEffect(() => {
    if (!list.data || current) return
    const first = list.data.find((entry) => !entry.error)
    if (first) select(first.id)
  }, [current, list.data, select])

  return (
    <HomeColumns>
      <aside className='relative flex min-h-0 flex-col border-r border-border/80 bg-[var(--surface-titlebar)]/55'>
        <ResizeEdge
          part='series'
          label='Resize the series list'
          initial={LIST.width}
          min={LIST.narrowest}
          max={LIST.widest}
        />
        {/* Above the Series heading and outside the list's scroll, so it stays put. */}
        {galleryOn && (
          <div className='shrink-0 px-2 pt-2'>
            <button
              type='button'
              className={cn(
                'flex h-11 w-full items-center gap-3 rounded-lg px-3 text-left text-[12px] font-medium outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset',
                galleryShown ? 'bg-foreground/[0.07]' : 'hover:bg-foreground/[0.04]',
              )}
              aria-current={galleryShown}
              onClick={showGallery}
            >
              <Search className='size-4 text-muted-foreground' />
              Gallery
            </button>
          </div>
        )}
        <header className='flex h-14 shrink-0 items-center gap-2 px-4'>
          <h2 className='text-[13px] font-semibold tracking-[-0.01em]'>Series</h2>
          <span className='rounded-full bg-muted px-2 py-0.5 text-[9px] text-muted-foreground tabular-nums'>
            {series.length}
          </span>
          <Button size='sm' className='ml-auto text-[11px]' onClick={() => setCreating(true)}>
            <Plus />
            New Series
          </Button>
        </header>

        <ScrollArea className='min-h-0 flex-1' viewportClassName='px-2 pb-2'>
          {list.isPending ? (
            <p className='px-3 py-6 text-center text-[11px] text-muted-foreground'>Loading…</p>
          ) : series.length === 0 ? (
            <div className='px-4 py-8 text-center'>
              <span className='mx-auto grid size-10 place-items-center rounded-xl bg-muted text-muted-foreground'>
                <Library className='size-[18px]' />
              </span>
              <p className='mt-3 text-[12px] font-medium'>No series yet</p>
              <p className='mt-1 text-[10px] leading-4 text-muted-foreground'>
                New Series makes a folder for one: its characters, terms, notes and chapters.
              </p>
            </div>
          ) : (
            <ul className='grid grid-cols-[minmax(0,1fr)] gap-0.5' aria-label='Series'>
              {/* minmax(0, 1fr) so a row is as wide as the list, not its title: an auto
                  column grows to the title's width and the scroll area clips it. */}
              {series.map((entry) => (
                <li key={entry.id}>
                  <button
                    type='button'
                    className={cn(
                      'flex w-full min-w-0 items-center gap-3 rounded-lg px-2 py-2 text-left outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset',
                      entry.id === current?.id && !sfx && !galleryShown
                        ? 'bg-foreground/[0.07]'
                        : 'hover:bg-foreground/[0.04]',
                    )}
                    onClick={() => !entry.error && select(entry.id)}
                    title={entry.error ?? entry.title}
                    aria-current={entry.id === current?.id && !sfx && !galleryShown}
                  >
                    <Cover
                      id={entry.id}
                      title={entry.title}
                      version={entry.cover}
                      className='w-9 rounded-md'
                    />
                    <span className='min-w-0'>
                      <span className='latin-ellipsis block truncate text-[12px] font-medium'>
                        {entry.title}
                      </span>
                      {entry.error ? (
                        <span className='mt-0.5 flex items-center gap-1 text-[10px] text-destructive'>
                          <AlertTriangle className='size-3' /> series.json doesn&apos;t load
                        </span>
                      ) : (
                        <span className='mt-0.5 block text-[10px] text-muted-foreground'>
                          {plural(entry.chapters, 'chapter')}
                          {galleryOn && entry.site && ` · ${entry.site}`}
                        </span>
                      )}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </ScrollArea>

        <footer className='grid shrink-0 gap-0.5 border-t border-border/70 p-2'>
          <Button
            variant='ghost'
            size='sm'
            className={cn(
              'justify-start text-[11px] text-muted-foreground',
              sfx && 'bg-foreground/[0.07] text-foreground',
            )}
            aria-current={sfx}
            onClick={showSfx}
          >
            <Volume2 />
            SFX glossary
            <UnsavedDot draft='sfx' />
          </Button>
          <Button
            variant='ghost'
            size='sm'
            className='justify-start text-[11px] text-muted-foreground'
            disabled={restoring}
            onClick={() => void restore()}
          >
            {restoring ? <LoaderCircle className='animate-spin' /> : <ArchiveRestore />}
            Restore series from backup…
          </Button>
          <Button
            variant='ghost'
            size='sm'
            className='justify-start text-[11px] text-muted-foreground'
            onClick={() => showProjects(true)}
          >
            <FolderOpen />
            Projects outside a series
          </Button>
          <Button
            variant='ghost'
            size='sm'
            className='justify-start text-[11px] text-muted-foreground'
            onClick={() => setSettingsOpen(true)}
          >
            <Settings />
            Settings
          </Button>
        </footer>
      </aside>

      <section className='min-h-0 min-w-0'>
        {galleryShown ? (
          <GalleryPage />
        ) : sfx ? (
          <SfxEditor />
        ) : current ? (
          <SeriesView key={current.id} id={current.id} />
        ) : (
          <div className='grid size-full place-items-center px-6 text-center text-[12px] text-muted-foreground'>
            {list.isPending ? '' : 'Make a series to start: New Series, at the top left.'}
          </div>
        )}
      </section>

      <NewSeriesDialog open={creating} onOpenChange={setCreating} />
    </HomeColumns>
  )
}
