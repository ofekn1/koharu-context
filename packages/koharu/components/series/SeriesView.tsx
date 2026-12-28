'use client'

import {
  Archive,
  Ellipsis,
  Globe,
  ImagePlus,
  LoaderCircle,
  Pencil,
  Plus,
  SquareStack,
  Trash2,
  Unlink,
} from 'lucide-react'
import { useState } from 'react'

import { gallery } from '@/components/gallery/GalleryPreferences'
import { LinkSiteDialog, UnlinkSiteDialog } from '@/components/gallery/LinkSiteDialog'
import { SiteChapters } from '@/components/gallery/SiteChapters'
import { useFeature } from '@/components/preferences/features'
import { call } from '@/lib/backend'
import { pageKey, pagesKey, projectKey, refresh } from '@/lib/queries'
import { commands, type ChapterState } from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@koharu/ui/components/dropdown-menu'
import { ScrollArea } from '@koharu/ui/components/scroll-area'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@koharu/ui/components/tabs'
import { toast } from '@koharu/ui/components/toast'

import { AddChapterDialog } from './AddChapterDialog'
import { AddChaptersDialog } from './AddChaptersDialog'
import { refreshSeries, type SeriesTab, useSeries, useSeriesHome, useSeriesList } from './api'
import { CastEditor } from './CastEditor'
import { ChapterList } from './ChapterList'
import { Cover } from './Cover'
import { DeleteDialog, type DeleteTarget } from './DeleteDialog'
import { FontsEditor } from './FontsEditor'
import { megabytes, plural } from './format'
import { NotesEditor, summaryField } from './NotesEditor'
import { RenameDialog } from './RenameDialog'
import { TitleDialog } from './TitleDialog'
import { UnsavedDot } from './UnsavedClose'

// Lines of text stay short enough to read on a wide window.
const readable = 'mx-auto w-full max-w-[976px]'

/** The selected series: its cover and summary, its chapters, Characters & Terms, and the notes. */
export function SeriesView({ id }: { id: string }) {
  const query = useSeries(id)
  const [adding, setAdding] = useState(false)
  const [addingSeveral, setAddingSeveral] = useState(false)
  const [editing, setEditing] = useState(false)
  const [coverBusy, setCoverBusy] = useState(false)
  const [backingUp, setBackingUp] = useState(false)
  const [deleting, setDeleting] = useState<DeleteTarget | null>(null)
  const [renaming, setRenaming] = useState<ChapterState | null>(null)
  const [linking, setLinking] = useState(false)
  const [unlinking, setUnlinking] = useState(false)
  const select = useSeriesHome((state) => state.select)
  const tab = useSeriesHome((state) => state.tab)
  const showTab = useSeriesHome((state) => state.showTab)
  const galleryOn = useFeature(gallery)
  const site = useSeriesList().data?.find((entry) => entry.id === id)?.site ?? null
  const overview = query.data

  if (!overview) {
    return (
      <div className='grid size-full place-items-center text-[11px] text-muted-foreground'>
        {query.isError ? (
          "This series didn't load. The error says why."
        ) : (
          <span className='flex items-center gap-2'>
            <LoaderCircle className='size-3.5 animate-spin' /> Reading the chapters…
          </span>
        )}
      </div>
    )
  }

  const { series, chapters } = overview
  const title = series.title ?? series.series
  const cast = (series.characters?.length ?? 0) + (series.terms?.length ?? 0)

  // The summary is edited in Series notes only, so the header's *Write one* opens that tab at it.
  const writeSummary = () => {
    showTab('notes')
    requestAnimationFrame(() => document.getElementById(summaryField(series.series))?.focus())
  }

  const changeCover = async () => {
    setCoverBusy(true)
    try {
      if (await call(commands.pickSeriesCover, series.series)) await refreshSeries(series.series)
    } catch {
      // The error toast says why.
    } finally {
      setCoverBusy(false)
    }
  }

  // A chapter of this series that's open is closed first, so the zip has it as last saved.
  const backUp = async () => {
    setBackingUp(true)
    const pending = toast.add({ type: 'loading', title: `Backing up ${title}…`, timeout: 0 })
    try {
      const backedUp = await call(commands.backUpSeries, series.series)
      toast.close(pending)
      if (!backedUp) return
      toast.add({
        type: 'success',
        title: `Backed up ${title}`,
        description: `${plural(backedUp.chapters, 'chapter')}, ${megabytes(backedUp.bytes)}.`,
      })
      await refresh(projectKey, pagesKey, pageKey)
      await refreshSeries(series.series)
    } catch {
      // The error toast says why.
      toast.close(pending)
    } finally {
      setBackingUp(false)
    }
  }

  return (
    <ScrollArea className='size-full'>
      <div className='w-full px-8 py-8'>
        {/* The text column stretches to the cover's height, so the buttons sit level with its
            bottom; the cover's button doesn't, or it centres the cover in a taller column. */}
        <header className={`flex gap-6 ${readable}`}>
          <button
            type='button'
            className='group relative shrink-0 self-start rounded-lg outline-none focus-visible:ring-2 focus-visible:ring-ring'
            onClick={() => void changeCover()}
            disabled={coverBusy}
            title='Change the cover'
          >
            <Cover
              id={series.series}
              title={title}
              version={overview.cover}
              className='w-[150px]'
            />
            <span className='absolute inset-0 grid place-items-center rounded-lg bg-black/45 text-[11px] font-medium text-white opacity-0 transition-opacity group-hover:opacity-100 group-focus-visible:opacity-100'>
              <span className='flex items-center gap-1.5'>
                <ImagePlus className='size-3.5' />
                {overview.cover ? 'Change cover' : 'Add a cover'}
              </span>
            </span>
          </button>

          <div className='flex min-w-0 flex-1 flex-col'>
            <div className='flex items-start gap-2'>
              <h1 className='min-w-0 flex-1 text-[24px] font-semibold tracking-[-0.03em] text-balance'>
                {title}
              </h1>
              {/* Kept apart from the everyday buttons, so it isn't pressed by accident. */}
              <DropdownMenu>
                <DropdownMenuTrigger
                  render={
                    <Button
                      variant='ghost'
                      size='icon-sm'
                      className='mt-1 shrink-0 text-muted-foreground'
                      aria-label='More for this series'
                      title='More for this series'
                    />
                  }
                >
                  <Ellipsis />
                </DropdownMenuTrigger>
                <DropdownMenuContent align='end' className='min-w-40'>
                  {galleryOn && (
                    <DropdownMenuItem className='text-[11px]' onClick={() => setLinking(true)}>
                      <Globe />
                      {series.site_url ? 'Change the site link…' : 'Link to a site…'}
                    </DropdownMenuItem>
                  )}
                  {galleryOn && series.site_url && (
                    <DropdownMenuItem className='text-[11px]' onClick={() => setUnlinking(true)}>
                      <Unlink />
                      Remove the site link…
                    </DropdownMenuItem>
                  )}
                  <DropdownMenuItem
                    className='text-[11px]'
                    disabled={backingUp}
                    onClick={() => void backUp()}
                  >
                    <Archive />
                    Back up series…
                  </DropdownMenuItem>
                  <DropdownMenuItem
                    variant='destructive'
                    className='text-[11px]'
                    onClick={() => setDeleting({ series: series.series, title, chapters })}
                  >
                    <Trash2 />
                    Delete series…
                  </DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
            </div>
            <p
              className='mt-0.5 truncate text-[10px] text-muted-foreground'
              title={overview.folder}
            >
              {plural(chapters.length, 'chapter')} · {overview.folder}
            </p>
            {series.summary ? (
              // Five lines fit beside the cover under a one-line title; the rest is in Series notes,
              // and in the tooltip.
              <p
                className='mt-3 line-clamp-5 text-[12px] leading-[1.65] whitespace-pre-line'
                title={series.summary}
              >
                {series.summary}
              </p>
            ) : (
              <p className='mt-3 text-[12px] text-muted-foreground'>
                No summary yet.{' '}
                <button
                  type='button'
                  className='text-primary underline-offset-4 hover:underline'
                  onClick={writeSummary}
                >
                  Write one
                </button>
              </p>
            )}
            <div className='mt-auto flex flex-wrap gap-2 pt-5'>
              <Button size='sm' className='text-[11px]' onClick={() => setAdding(true)}>
                <Plus />
                Add Chapter
              </Button>
              <Button
                variant='outline'
                size='sm'
                className='text-[11px]'
                onClick={() => setAddingSeveral(true)}
              >
                <SquareStack />
                Add several
              </Button>
              <Button
                variant='outline'
                size='sm'
                className='text-[11px]'
                onClick={() => setEditing(true)}
              >
                <Pencil />
                Title
              </Button>
            </div>
          </div>
        </header>

        <Tabs value={tab} onValueChange={(next) => showTab(next as SeriesTab)} className='mt-8'>
          <TabsList
            variant='line'
            className={`h-9 justify-start rounded-none border-b border-border/70 pb-0 ${readable}`}
          >
            <TabsTrigger value='chapters' className='flex-none px-3 text-[12px]'>
              Chapters <span className='text-muted-foreground tabular-nums'>{chapters.length}</span>
            </TabsTrigger>
            <TabsTrigger value='cast' className='flex-none px-3 text-[12px]'>
              Characters &amp; Terms{' '}
              <span className='text-muted-foreground tabular-nums'>{cast}</span>
              <UnsavedDot draft={`cast:${series.series}`} />
            </TabsTrigger>
            <TabsTrigger value='notes' className='flex-none px-3 text-[12px]'>
              Series notes
              <UnsavedDot draft={`notes:${series.series}`} />
            </TabsTrigger>
            <TabsTrigger value='fonts' className='flex-none px-3 text-[12px]'>
              Fonts
            </TabsTrigger>
          </TabsList>
          <TabsContent value='chapters' className={`pt-4 ${readable}`}>
            <ChapterList
              series={series.series}
              chapters={chapters}
              onRename={setRenaming}
              onDelete={(chapter) =>
                setDeleting({ series: series.series, title, chapters, chapter })
              }
            />
            {galleryOn && <SiteChapters series={series} title={title} site={site} />}
          </TabsContent>
          {/* The tables take the window's whole width. */}
          <TabsContent value='cast' className='pt-4'>
            <CastEditor overview={overview} draft={`cast:${series.series}`} />
          </TabsContent>
          <TabsContent value='notes' className={`pt-4 ${readable}`}>
            <NotesEditor series={series} />
          </TabsContent>
          <TabsContent value='fonts' className={`pt-4 ${readable}`}>
            <FontsEditor series={series} chapters={chapters} />
          </TabsContent>
        </Tabs>
      </div>

      <AddChapterDialog series={series} open={adding} onOpenChange={setAdding} />
      <AddChaptersDialog series={series} open={addingSeveral} onOpenChange={setAddingSeveral} />
      <TitleDialog series={series} open={editing} onOpenChange={setEditing} />
      {galleryOn && (
        <>
          <LinkSiteDialog series={series} open={linking} onOpenChange={setLinking} />
          <UnlinkSiteDialog
            series={series}
            site={site ?? 'the site'}
            open={unlinking}
            onOpenChange={setUnlinking}
          />
        </>
      )}
      <RenameDialog
        series={series.series}
        chapter={renaming}
        taken={chapters.map((chapter) => chapter.id).filter((id) => id !== renaming?.id)}
        onClose={() => setRenaming(null)}
      />
      <DeleteDialog
        target={deleting}
        onClose={() => setDeleting(null)}
        onDeleted={() => {
          if (!deleting?.chapter) select(null)
        }}
      />
    </ScrollArea>
  )
}
