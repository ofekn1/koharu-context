'use client'

import { useIsMutating, useMutation, useQueryClient } from '@tanstack/react-query'
import { revealItemInDir } from '@tauri-apps/plugin-opener'
import { create } from 'zustand'

import { call } from '@/lib/backend'
import { exportKey } from '@/lib/queries'
import { commands, type ExportFormat, type PageFormat } from '@koharu/bridge/protocol'
import { toast } from '@koharu/ui/components/toast'

import { refreshSeries, remember, remembered } from './api'
import { plural } from './format'

export type Choice = { label: string; format: ExportFormat; pages: PageFormat }

export const archives: Choice[] = [
  { label: 'CBZ · JPEG', format: 'cbz', pages: 'jpeg' },
  { label: 'CBZ · WebP', format: 'cbz', pages: 'webp' },
  { label: 'CBZ · PNG', format: 'cbz', pages: 'png' },
]
export const folders: Choice[] = [
  { label: 'JPEG pages', format: 'png', pages: 'jpeg' },
  { label: 'WebP pages', format: 'png', pages: 'webp' },
  { label: 'PNG pages', format: 'png', pages: 'png' },
  { label: 'PSD files', format: 'psd', pages: 'png' },
]

const LAST = 'koharu-fork.export.last'
const lastKey = (series: string) => `${LAST}.${series}`
const idOf = (choice: Choice) => `${choice.format}-${choice.pages}`

// The choices made since the window opened, over the ones it kept from before.
const useChosen = create<{ chosen: Record<string, string> }>(() => ({ chosen: {} }))

function choose(series: string, choice: Choice) {
  remember(lastKey(series), idOf(choice))
  useChosen.setState(({ chosen }) => ({ chosen: { ...chosen, [series]: idOf(choice) } }))
}

/** What the series was last exported as, or null before its first export or with no series. It's
 * this window's own, kept across restarts, and never in `series.json`. */
export function useLastChoice(series: string | null): Choice | null {
  const chosen = useChosen((state) => (series ? state.chosen[series] : undefined))
  if (!series) return null
  const id = chosen ?? remembered(lastKey(series))
  return [...archives, ...folders].find((choice) => idOf(choice) === id) ?? null
}

type Export = { series: string; chapters: string[]; choice: Choice }

/** Exports chapters of a series, from its page or from the open chapter's File menu. Only one
 * export runs at a time, a project's own included, so `exporting` is the same everywhere. */
export function useSeriesExport() {
  const client = useQueryClient()
  const exporting = useIsMutating({ mutationKey: exportKey }) > 0
  const { mutate } = useMutation({
    mutationKey: exportKey,
    mutationFn: ({ series, chapters, choice }: Export) => exportChapters(series, chapters, choice),
  })
  const run = (series: string, chapters: string[], choice: Choice) => {
    // Asked of the client, not `exporting`: a second click can come before the button that would
    // stop it renders disabled, and two exports of a chapter would write over each other.
    if (client.isMutating({ mutationKey: exportKey }) > 0) return
    choose(series, choice)
    mutate({ series, chapters, choice })
  }
  return { run, exporting }
}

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
    const done = exports.flatMap(({ chapter, path }) => (path ? [{ chapter, path }] : []))
    if (done.length) {
      const paths = done.map(({ path }) => path)
      toast.add({
        type: 'success',
        title: `Exported ${done.length === 1 ? done[0].chapter : plural(done.length, 'chapter')}`,
        description: done.length === 1 ? done[0].path : 'To the series’ export folder.',
        // Longer than a plain toast, to leave time to reach its button.
        timeout: 10_000,
        actionProps: {
          children: 'Show in folder',
          onClick: () => void call(revealItemInDir, paths).catch(() => undefined),
        },
      })
    }
    for (const { chapter, error } of exports) {
      if (!error) continue
      toast.add({
        type: 'error',
        title: `${chapter} didn't export`,
        description: error,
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
