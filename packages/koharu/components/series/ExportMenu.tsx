'use client'

import type { ReactElement } from 'react'

import { call } from '@/lib/backend'
import { commands, type ExportFormat, type PageFormat } from '@koharu/bridge/protocol'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@koharu/ui/components/dropdown-menu'
import { toast } from '@koharu/ui/components/toast'

import { refreshSeries } from './api'
import { plural } from './format'

type Choice = { label: string; format: ExportFormat; pages: PageFormat }

const archives: Choice[] = [
  { label: 'CBZ · JPEG', format: 'cbz', pages: 'jpeg' },
  { label: 'CBZ · WebP', format: 'cbz', pages: 'webp' },
  { label: 'CBZ · PNG', format: 'cbz', pages: 'png' },
]
const folders: Choice[] = [
  { label: 'JPEG pages', format: 'png', pages: 'jpeg' },
  { label: 'WebP pages', format: 'png', pages: 'webp' },
  { label: 'PNG pages', format: 'png', pages: 'png' },
  { label: 'PSD files', format: 'psd', pages: 'png' },
]

/** Exports the chapters to the series' `export` folder, one at a time, and says how each went. */
async function exportChapters(series: string, chapters: string[], choice: Choice) {
  const what = chapters.length === 1 ? chapters[0] : plural(chapters.length, 'chapter')
  const pending = toast.add({
    type: 'loading',
    title: `Exporting ${what} as ${choice.label}…`,
    timeout: 0,
  })
  try {
    const exports = await call(
      commands.exportSeriesChapters,
      series,
      chapters,
      choice.format,
      choice.pages,
    )
    toast.close(pending)
    const failed = exports.filter((exported) => exported.error)
    const done = exports.filter((exported) => exported.path)
    if (done.length) {
      toast.add({
        type: 'success',
        title: `Exported ${done.length === 1 ? done[0].chapter : plural(done.length, 'chapter')}`,
        description:
          done.length === 1 ? (done[0].path ?? undefined) : 'To the series’ export folder.',
      })
    }
    for (const exported of failed) {
      toast.add({
        type: 'error',
        title: `${exported.chapter} didn't export`,
        description: exported.error ?? undefined,
        timeout: 0,
      })
    }
  } catch {
    // The error toast says why.
    toast.close(pending)
  } finally {
    await refreshSeries(series)
  }
}

/** The export formats for `chapters`, opened from `trigger`. */
export function ExportMenu({
  series,
  chapters,
  trigger,
  onExporting,
}: {
  series: string
  chapters: string[]
  trigger: ReactElement
  onExporting: (exporting: boolean) => void
}) {
  const run = async (choice: Choice) => {
    onExporting(true)
    try {
      await exportChapters(series, chapters, choice)
    } finally {
      onExporting(false)
    }
  }
  const items = (choices: Choice[]) =>
    choices.map((choice) => (
      <DropdownMenuItem key={choice.label} className='text-[11px]' onClick={() => void run(choice)}>
        {choice.label}
      </DropdownMenuItem>
    ))
  return (
    <DropdownMenu>
      <DropdownMenuTrigger render={trigger} />
      <DropdownMenuContent align='end' className='min-w-40'>
        <DropdownMenuGroup>
          <DropdownMenuLabel className='text-[10px]'>One file</DropdownMenuLabel>
          {items(archives)}
        </DropdownMenuGroup>
        <DropdownMenuSeparator />
        <DropdownMenuGroup>
          <DropdownMenuLabel className='text-[10px]'>A folder</DropdownMenuLabel>
          {items(folders)}
        </DropdownMenuGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}
