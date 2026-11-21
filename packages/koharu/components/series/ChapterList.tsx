'use client'

import { BookOpen, Download, LoaderCircle, Pencil, Trash2, X } from 'lucide-react'
import { useState } from 'react'

import { call } from '@/lib/backend'
import { commands, type ChapterState } from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import { Checkbox } from '@koharu/ui/components/checkbox'
import { Tooltip, TooltipContent, TooltipTrigger } from '@koharu/ui/components/tooltip'
import { cn } from '@koharu/ui/lib/utils'

import { chapterOpened } from './api'
import { ExportMenu } from './ExportMenu'
import { chapterBadge, plural, when, type Badge } from './format'

const tones: Record<Badge['tone'], string> = {
  muted: 'bg-muted text-muted-foreground',
  active: 'bg-primary/10 text-primary',
  done: 'bg-emerald-500/12 text-emerald-700 dark:text-emerald-300',
  problem: 'bg-destructive/10 text-destructive',
}

export function StepBadge({ chapter }: { chapter: ChapterState }) {
  const badge = chapterBadge(chapter)
  const pill = (
    <span
      className={cn(
        'inline-flex h-5 items-center rounded-full px-2 text-[10px] font-medium whitespace-nowrap tabular-nums',
        tones[badge.tone],
      )}
    >
      {badge.label}
    </span>
  )
  if (!badge.detail) return pill
  return (
    <Tooltip>
      <TooltipTrigger render={<span />}>{pill}</TooltipTrigger>
      <TooltipContent side='top' className='max-w-[280px] text-[10px]'>
        {badge.detail}
      </TooltipContent>
    </Tooltip>
  )
}

export function ChapterList({
  series,
  chapters,
  onRename,
  onDelete,
}: {
  series: string
  chapters: ChapterState[]
  onRename: (chapter: ChapterState) => void
  onDelete: (chapter: string) => void
}) {
  const [opening, setOpening] = useState<string | null>(null)
  const [exporting, setExporting] = useState(false)
  // Chapter IDs, kept in the list's order. A deleted chapter drops out by itself.
  const [picked, setPicked] = useState<ReadonlySet<string>>(new Set())
  const selected = chapters.map((chapter) => chapter.id).filter((id) => picked.has(id))
  const busy = opening !== null || exporting

  const pick = (chapter: string, on: boolean) =>
    setPicked((current) => {
      const next = new Set(current)
      if (on) next.add(chapter)
      else next.delete(chapter)
      return next
    })

  const open = async (chapter: string) => {
    if (opening) return
    setOpening(chapter)
    try {
      await call(commands.openSeriesChapter, series, chapter)
      await chapterOpened(series)
    } catch {
      setOpening(null)
    }
  }

  if (chapters.length === 0) {
    return (
      <div className='grid place-items-center rounded-xl border border-dashed border-border/80 px-6 py-12 text-center'>
        <div>
          <span className='mx-auto grid size-10 place-items-center rounded-xl bg-muted text-muted-foreground'>
            <BookOpen className='size-[18px]' />
          </span>
          <p className='mt-3 text-[12px] font-medium'>No chapters yet</p>
          <p className='mt-1 text-[10px] leading-4 text-muted-foreground'>
            Add Chapter makes one from its pages, or moves a project in from the project list.
          </p>
        </div>
      </div>
    )
  }

  return (
    <div>
      {selected.length > 0 && (
        <div className='mb-2 flex items-center gap-2 text-[11px]'>
          <span className='text-muted-foreground tabular-nums'>{selected.length} selected</span>
          <ExportMenu
            series={series}
            chapters={selected}
            onExporting={setExporting}
            trigger={
              <Button size='sm' variant='outline' className='text-[11px]' disabled={busy}>
                {exporting ? <LoaderCircle className='animate-spin' /> : <Download />}
                Export these chapters
              </Button>
            }
          />
          <Button
            size='sm'
            variant='ghost'
            className='text-[11px] text-muted-foreground'
            onClick={() => setPicked(new Set())}
          >
            <X />
            Clear
          </Button>
        </div>
      )}
      <ul
        className='overflow-hidden rounded-xl border border-border/80 bg-[var(--surface-panel)]'
        aria-label='Chapters'
      >
        {chapters.map((chapter) => {
          const openable = chapter.step !== 'missing'
          return (
            <li
              key={chapter.id}
              className='group flex items-center border-b border-border/60 last:border-b-0 hover:bg-foreground/[0.035]'
            >
              <Checkbox
                className='ml-4'
                aria-label={`Select ${chapter.id}`}
                checked={picked.has(chapter.id)}
                onCheckedChange={(on) => pick(chapter.id, on)}
                disabled={!openable}
              />
              <button
                type='button'
                className='grid min-w-0 flex-1 grid-cols-[minmax(0,1fr)_auto_96px_112px] items-center gap-4 px-4 py-2.5 text-left outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset disabled:cursor-default'
                onClick={() => void open(chapter.id)}
                disabled={!openable || busy}
                title={openable ? `Open ${chapter.id}` : undefined}
              >
                <span className='flex min-w-0 items-center gap-2'>
                  {opening === chapter.id ? (
                    <LoaderCircle className='size-3.5 shrink-0 animate-spin text-primary' />
                  ) : (
                    <BookOpen className='size-3.5 shrink-0 text-muted-foreground' />
                  )}
                  <span className='font-mono text-[11px] font-medium'>{chapter.id}</span>
                  {chapter.title && (
                    <span className='truncate text-[11px] text-muted-foreground'>
                      {chapter.title}
                    </span>
                  )}
                </span>
                <StepBadge chapter={chapter} />
                <span className='text-right text-[10px] text-muted-foreground tabular-nums'>
                  {chapter.pages ? plural(chapter.pages, 'page') : '—'}
                </span>
                <span className='text-right text-[10px] text-muted-foreground tabular-nums'>
                  {chapter.edited ? when(chapter.edited) : '—'}
                </span>
              </button>
              <ExportMenu
                series={series}
                chapters={[chapter.id]}
                onExporting={setExporting}
                trigger={
                  <Button
                    type='button'
                    size='icon-sm'
                    variant='ghost'
                    className='size-7 shrink-0 text-muted-foreground opacity-0 group-hover:opacity-100 hover:text-foreground focus-visible:opacity-100 data-popup-open:opacity-100'
                    aria-label={`Export ${chapter.id}`}
                    title={`Export ${chapter.id}`}
                    disabled={!openable || busy}
                  >
                    <Download className='size-3.5' />
                  </Button>
                }
              />
              <Button
                type='button'
                size='icon-sm'
                variant='ghost'
                className='size-7 shrink-0 text-muted-foreground opacity-0 group-hover:opacity-100 hover:text-foreground focus-visible:opacity-100'
                aria-label={`Rename ${chapter.id}`}
                title={`Rename ${chapter.id}`}
                onClick={() => onRename(chapter)}
                disabled={!openable || busy}
              >
                <Pencil className='size-3.5' />
              </Button>
              <Button
                type='button'
                size='icon-sm'
                variant='ghost'
                className='mr-2 size-7 shrink-0 text-muted-foreground opacity-0 group-hover:opacity-100 hover:text-foreground focus-visible:opacity-100'
                aria-label={`Delete ${chapter.id}`}
                title={`Delete ${chapter.id}`}
                onClick={() => onDelete(chapter.id)}
                disabled={busy}
              >
                <Trash2 className='size-3.5' />
              </Button>
            </li>
          )
        })}
      </ul>
    </div>
  )
}
