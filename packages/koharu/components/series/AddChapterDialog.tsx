'use client'

import { FileImage, Folder, FolderInput } from 'lucide-react'
import { useEffect, useState, type FormEvent } from 'react'

import { call } from '@/lib/backend'
import { commands, type ProjectSummary, type Series } from '@koharu/bridge/protocol'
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

import { chapterOpened, refreshSeries } from './api'
import { nextChapterId, optional } from './format'

type Source = 'files' | 'folder' | 'project'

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
]

export function AddChapterDialog({
  series,
  open,
  onOpenChange,
}: {
  series: Series
  open: boolean
  onOpenChange: (open: boolean) => void
}) {
  const [chapter, setChapter] = useState('')
  const [title, setTitle] = useState('')
  const [source, setSource] = useState<Source>('folder')
  const [projects, setProjects] = useState<ProjectSummary[]>([])
  const [project, setProject] = useState('')
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    if (!open) return
    setChapter(nextChapterId(series))
    setTitle('')
    void call(commands.listProjects)
      .then((listed) => {
        setProjects(listed)
        setProject((current) => current || listed[0]?.name || '')
      })
      .catch(() => undefined)
  }, [open, series])

  const ready = chapter.trim() !== '' && (source !== 'project' || project !== '')

  const add = async (event: FormEvent) => {
    event.preventDefault()
    if (!ready || busy) return
    setBusy(true)
    try {
      if (source === 'project') {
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

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!busy) onOpenChange(next)
      }}
    >
      <DialogContent className='grid-cols-1 gap-4 p-5 sm:max-w-md'>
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

          <fieldset className='grid gap-1.5' disabled={busy}>
            <legend className='mb-1.5 text-[11px] font-medium'>Its pages</legend>
            {sources.map(({ value, label, hint, icon: Icon }) => (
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
                  It leaves the project list and becomes {chapter || 'this chapter'}, with its pages
                  and stage 1 as they are.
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
            {busy ? 'Adding…' : source === 'project' ? 'Move it in and open' : 'Choose pages…'}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
