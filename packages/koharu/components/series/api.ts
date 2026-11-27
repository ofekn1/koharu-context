'use client'

import { useQuery } from '@tanstack/react-query'
import { useCallback, useState } from 'react'
import { create } from 'zustand'

import { call } from '@/lib/backend'
import { pageKey, pagesKey, projectKey, refresh } from '@/lib/queries'
import { commands } from '@koharu/bridge/protocol'

export const seriesListKey = ['series-list'] as const
export const seriesKey = (id: string) => ['series', id] as const

// The home page refetches each time it shows, since closing a chapter may have moved it on.
export function useSeriesList() {
  return useQuery({
    queryKey: seriesListKey,
    queryFn: () => call(commands.listSeries),
    staleTime: 0,
    refetchOnMount: 'always',
  })
}

export function useSeries(id: string | null) {
  return useQuery({
    queryKey: seriesKey(id ?? ''),
    queryFn: () => call(commands.getSeries, id ?? ''),
    enabled: id !== null,
    staleTime: 0,
    refetchOnMount: 'always',
  })
}

export async function refreshSeries(id?: string): Promise<void> {
  await refresh(seriesListKey, ...(id ? [seriesKey(id)] : []))
}

/** After a chapter opens, the editor takes over, as when upstream opens a project. */
export async function chapterOpened(series: string): Promise<void> {
  await refresh(projectKey, pagesKey, pageKey, seriesListKey, seriesKey(series))
}

// Unsaved edits on the series home, by editor and series. Kept outside the editors, so leaving
// them (another tab, another series, a chapter, Settings) loses nothing: they come back as they
// were left, still unsaved. No entry means nothing is being edited.
const useDrafts = create<{ drafts: Record<string, unknown> }>(() => ({ drafts: {} }))

/** An editor's unsaved draft: in the series home's store under `key`, or only in the component with
 * `key` null. Undefined while nothing is being edited. */
export function useDraft<T>(
  key: string | null,
): [T | undefined, (update: (draft: T | undefined) => T | undefined) => void] {
  const [local, setLocal] = useState<T>()
  const stored = useDrafts((state) => (key ? (state.drafts[key] as T | undefined) : undefined))
  const set = useCallback(
    (update: (draft: T | undefined) => T | undefined) => {
      if (!key) {
        setLocal(update)
        return
      }
      useDrafts.setState((state) => {
        const drafts = { ...state.drafts }
        const next = update(drafts[key] as T | undefined)
        if (next === undefined) delete drafts[key]
        else drafts[key] = next
        return { drafts }
      })
    },
    [key],
  )
  return [key ? stored : local, set]
}

/** Drops a series' drafts, once it's deleted. */
export function dropDrafts(series: string): void {
  useDrafts.setState((state) => ({
    drafts: Object.fromEntries(
      Object.entries(state.drafts).filter(([key]) => !key.endsWith(`:${series}`)),
    ),
  }))
}

/** A choice kept across restarts, or null when there's none or storage is unavailable. */
export function remembered(key: string): string | null {
  try {
    return typeof window === 'undefined' ? null : localStorage.getItem(key)
  } catch {
    return null
  }
}

/** Keeps a choice across restarts, or forgets it with null. */
export function remember(key: string, value: string | null): void {
  try {
    if (value === null) localStorage.removeItem(key)
    else localStorage.setItem(key, value)
  } catch {
    // It just isn't remembered after a restart.
  }
}

const SELECTED = 'koharu-fork.series.selected'

export type SeriesTab = 'chapters' | 'cast' | 'notes' | 'fonts'

type HomeState = {
  selected: string | null
  /** The series page's tab, kept so the editor's link to a series' fonts opens on them. */
  tab: SeriesTab
  showTab: (tab: SeriesTab) => void
  /** Upstream's own project list, for projects outside any series. */
  projects: boolean
  /** The shared SFX glossary in place of the selected series. */
  sfx: boolean
  /** The gallery page in place of the selected series. */
  gallery: boolean
  select: (id: string | null) => void
  showProjects: (projects: boolean) => void
  showSfx: () => void
  showGallery: () => void
}

// Kept outside the page, so closing a chapter comes back to the same series.
export const useSeriesHome = create<HomeState>((set) => ({
  selected: remembered(SELECTED),
  tab: 'chapters',
  showTab: (tab) => set({ tab }),
  projects: false,
  sfx: false,
  gallery: false,
  select: (selected) => {
    remember(SELECTED, selected)
    set({ selected, tab: 'chapters', sfx: false, gallery: false })
  },
  showProjects: (projects) => set({ projects }),
  showSfx: () => set({ sfx: true, gallery: false }),
  showGallery: () => set({ gallery: true, sfx: false }),
}))

export const sfxKey = ['sfx-glossary'] as const

/** The SFX glossary shared by every series. Only its editor saves it, and refreshes it. */
export function useSfxGlossary() {
  return useQuery({ queryKey: sfxKey, queryFn: () => call(commands.getSfxGlossary) })
}
