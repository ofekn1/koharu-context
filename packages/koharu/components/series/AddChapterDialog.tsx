'use client'

import { Channel } from '@tauri-apps/api/core'
import { FileImage, Folder, FolderInput, Globe } from 'lucide-react'
import { useEffect, useState, type FormEvent } from 'react'

import { gallery } from '@/components/gallery/GalleryPreferences'
import { SiteChapterPicker, type SitePick } from '@/components/gallery/SiteChapterPicker'
import { pageTimer } from '@/components/gallery/sites'
import { call } from '@/lib/backend'
import { commands, type ProjectSummary, type Series, type SitePages } from '@koharu/bridge/protocol'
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
import { NativeSelect, NativeSelectOption } from '@koharu/ui/components/native-select'
import { cn } from '@koharu/ui/lib/utils'

import { useFeature } from '../preferences/features'
import { chapterOpened, refreshSeries } from './api'
import { errorText, nextChapterId, optional } from './format'

type Source = 'files' | 'folder' | 'project' | 'site'

const sources: { value: Source; label: string; hint: string; icon: typeof Folder }[] = [
  {
    value: 'folder',
    label: 'A folder of pages',
    hint: 'Every image in it, in name order',
    icon: Folder,
  },
  { value: 'files', label: 'Page files', hint: 'Images, a CBZ, a RAR or a PDF', icon: FileImage },
  {
    value: 'project',
    label: 'A project from the project list',
    hint: 'Moved into the series, as it is',
    icon: FolderInput,
  },
  {
    value: 'site',
    label: 'From a site',
    hint: "A chapter from the series' site, or a pasted link",
    icon: Globe,
  },
]

/** A site chapter's download, from its first page to the chapter opening or failing. */
type Download =
  | { state: 'downloading'; site: string; pages: SitePages | null; left: string | null }
  | { state: 'failed'; error: string }

export function AddChapterDialog({
  series,
  open,
  onOpenChange,
}: {
  series: Series
  open: boolean
  onOpenChange: (open: boolean) => void
}) {
  const galleryOn = useFeature(gallery)
  const [chapter, setChapter] = useState('')
  const [title, setTitle] = useState('')
  const [source, setSource] = useState<Source>('folder')
  const [projects, setProjects] = useState<ProjectSummary[]>([])
  const [project, setProject] = useState('')
  const [sitePick, setSitePick] = useState<SitePick | null>(null)
  const [download, setDownload] = useState<Download | null>(null)
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    if (!open) return
    setChapter(nextChapterId(series))
    setTitle('')
    setDownload(null)
    void call(commands.listProjects)
      .then((listed) => {
        setProjects(listed)
        setProject((current) => current || listed[0]?.name || '')
      })
      .catch(() => undefined)
  }, [open, series])

  // Off, From a site isn't there, as if the gallery weren't.
  useEffect(() => {
    if (!galleryOn && source === 'site') setSource('folder')
  }, [galleryOn, source])

  // A picked site chapter fills the ID its title gives and its title, which can still be changed.
  const pickedUrl = sitePick?.chapter.url
  useEffect(() => {
    if (!sitePick) return
    setChapter(sitePick.chapter.id || nextChapterId(series))
    setTitle(sitePick.chapter.title)
    // Only a new pick fills them, so a typed ID stays while the rest of the pick settles.
    // eslint-disable-next-line react/exhaustive-deps
  }, [pickedUrl])

  // Said here, before a pick or a download, rather than by the refusal after it.
  const taken = (series.chapters ?? []).some(
    ({ id }) => id.toLowerCase() === chapter.trim().toLowerCase(),
  )
  const ready =
    chapter.trim() !== '' &&
    !taken &&
    (source !== 'project' || project !== '') &&
    (source !== 'site' || sitePick !== null)

  const addFromSite = async (pick: SitePick) => {
    setDownload({ state: 'downloading', site: pick.site, pages: null, left: null })
    const pages = new Channel<SitePages>()
    const timer = pageTimer()
    pages.onmessage = (progress) => {
      const left = timer(progress)
      setDownload((current) =>
        current?.state === 'downloading' ? { ...current, pages: progress, left } : current,
      )
    }
    try {
      // Not `call`: a failure is the dialog's own step, not a toast.
      await commands.addSiteChapter(
        series.series,
        chapter,
        optional(title),
        pick.chapter.url,
        pick.link,
        true,
        pages,
      )
      return true
    } catch (error) {
      setDownload({ state: 'failed', error: errorText(error) })
      return false
    }
  }

  const add = async (event?: FormEvent) => {
    event?.preventDefault()
    if (!ready || busy) return
    setBusy(true)
    try {
      if (source === 'site') {
        if (!sitePick || !(await addFromSite(sitePick))) return
      } else if (source === 'project') {
        await call(commands.moveProjectToSeries, series.series, chapter, optional(title), project)
      } else {
        const added = await call(
          commands.addSeriesChapter,
          series.series,
          chapter,
          optional(title),
          source,
        )
        if (!added) return
      }
      onOpenChange(false)
      await chapterOpened(series.series)
    } catch {
      await refreshSeries(series.series)
    } finally {
      setBusy(false)
    }
  }

  const label = chapter.trim() || 'the chapter'

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!busy) onOpenChange(next)
      }}
    >
      <DialogContent className='grid-cols-1 gap-4 p-5 sm:max-w-md'>
        {download?.state === 'downloading' ? (
          <>
            <DialogHeader>
              <DialogTitle className='text-[15px]'>Adding {label}…</DialogTitle>
              <DialogDescription className='text-[11px]'>
                The chapter is made once every page is in, then it opens.
              </DialogDescription>
            </DialogHeader>
            <div className='grid gap-2 text-[12px]'>
              <span className='flex'>
                <span className='flex-1'>
                  {download.pages
                    ? `Page ${download.pages.done} of ${download.pages.total}${download.left ? ` · ${download.left}` : ''}`
                    : 'Reading the chapter…'}
                </span>
                <span className='text-[11px] text-muted-foreground'>from {download.site}</span>
              </span>
              <span className='h-1.5 overflow-hidden rounded-full bg-muted'>
                <span
                  className='block h-full bg-primary transition-[width]'
                  style={{
                    width: download.pages
                      ? `${(100 * download.pages.done) / Math.max(1, download.pages.total)}%`
                      : '0%',
                  }}
                />
              </span>
            </div>
            <DialogFooter className='-mx-5 -mb-5 px-5'>
              <Button
                type='button'
                variant='outline'
                onClick={() => void commands.stopSiteChapter()}
              >
                Cancel
              </Button>
            </DialogFooter>
          </>
        ) : download?.state === 'failed' ? (
          <>
            <DialogHeader>
              <DialogTitle className='text-[15px]'>{label} wasn&apos;t added</DialogTitle>
              <DialogDescription className='text-[12px] text-foreground/85'>
                {download.error}
              </DialogDescription>
            </DialogHeader>
            <DialogFooter className='-mx-5 -mb-5 px-5'>
              <Button type='button' variant='outline' onClick={() => setDownload(null)}>
                Close
              </Button>
              <Button type='button' onClick={() => void add()}>
                Try again
              </Button>
            </DialogFooter>
          </>
        ) : null}
        {/* Hidden, not unmounted, while a download shows, so the site's pick stays as it was. */}
        <div className={cn('contents', download && 'hidden')}>
          <DialogHeader>
            <DialogTitle className='text-[15px]'>Add a chapter</DialogTitle>
            <DialogDescription className='text-[11px]'>
              Makes the chapter&apos;s Koharu project inside the series, imports its pages and opens
              it.
            </DialogDescription>
          </DialogHeader>

          <form
            id='add-chapter'
            className='grid grid-cols-1 gap-3'
            onSubmit={(event) => void add(event)}
          >
            <div className='grid grid-cols-[110px_minmax(0,1fr)] gap-3'>
              <label className='grid grid-cols-1 gap-1.5 text-[11px] font-medium'>
                Chapter
                <Input
                  value={chapter}
                  onChange={(event) => setChapter(event.target.value)}
                  autoComplete='off'
                  spellCheck={false}
                  disabled={busy}
                  className='h-9 font-mono text-[12px]'
                />
              </label>
              <label className='grid grid-cols-1 gap-1.5 text-[11px] font-medium'>
                Title <span className='sr-only'>(optional)</span>
                <Input
                  value={title}
                  onChange={(event) => setTitle(event.target.value)}
                  placeholder='Optional'
                  autoComplete='off'
                  disabled={busy}
                  className='h-9 text-[12px]'
                />
              </label>
            </div>
            {taken && (
              <p className='-mt-1.5 text-[11px] text-destructive'>
                The series has {chapter.trim()} already. Pick another chapter ID.
              </p>
            )}

            <fieldset className='grid gap-1.5' disabled={busy}>
              <legend className='mb-1.5 text-[11px] font-medium'>Its pages</legend>
              {sources
                .filter(({ value }) => value !== 'site' || galleryOn)
                .map(({ value, label, hint, icon: Icon }) => (
                  <label
                    key={value}
                    className={cn(
                      'flex cursor-pointer items-center gap-3 rounded-lg border px-3 py-2 text-[11px] transition-colors',
                      source === value
                        ? 'border-primary/60 bg-primary/[0.06]'
                        : 'border-border/80 hover:bg-foreground/[0.03]',
                    )}
                  >
                    <input
                      type='radio'
                      name='source'
                      value={value}
                      checked={source === value}
                      onChange={() => setSource(value)}
                      className='sr-only'
                    />
                    <Icon className='size-4 shrink-0 text-muted-foreground' />
                    <span className='min-w-0'>
                      <span className='block font-medium'>{label}</span>
                      <span className='block text-[10px] text-muted-foreground'>{hint}</span>
                    </span>
                  </label>
                ))}
            </fieldset>

            {source === 'site' && (
              <SiteChapterPicker series={series} disabled={busy} onPick={setSitePick} />
            )}

            {source === 'project' &&
              (projects.length ? (
                <label className='grid grid-cols-1 gap-1.5 text-[11px] font-medium'>
                  Project
                  <NativeSelect
                    value={project}
                    onChange={(event) => setProject(event.target.value)}
                    disabled={busy}
                    className='w-full text-[12px]'
                  >
                    {projects.map(({ name }) => (
                      <NativeSelectOption key={name} value={name}>
                        {name}
                      </NativeSelectOption>
                    ))}
                  </NativeSelect>
                  <span className='text-[10px] font-normal text-muted-foreground'>
                    It leaves the project list and becomes {chapter || 'this chapter'}, with its
                    pages and stage 1 as they are.
                  </span>
                </label>
              ) : (
                <p className='text-[11px] text-muted-foreground'>
                  The project list is empty: every project is in a series already.
                </p>
              ))}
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
            <Button type='submit' form='add-chapter' disabled={!ready || busy}>
              {busy
                ? 'Adding…'
                : source === 'project'
                  ? 'Move it in and open'
                  : source === 'site'
                    ? 'Download and open'
                    : 'Choose pages…'}
            </Button>
          </DialogFooter>
        </div>
      </DialogContent>
    </Dialog>
  )
}
