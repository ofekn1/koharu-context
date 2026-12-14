'use client'

import { useQuery } from '@tanstack/react-query'
import { useCallback, useRef, useState } from 'react'
import { create } from 'zustand'

import { call } from '@/lib/backend'
import { pageKey, pagesKey, projectKey, queryClient, refresh } from '@/lib/queries'
import { commands, type SeriesSummary } from '@koharu/bridge/protocol'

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

/** The editor a draft belongs to: its series (null for the SFX list, which every series shares)
 * and its name, for the question asked when the window closes, and how its draft is saved without
 * the editor on screen. */
export type DraftOwner<T> = {
  series: string | null
  editor: string
  save: (draft: T) => Promise<void>
}

/** Where a draft is, by its series' title as the series list has it now, so a rename made since the
 * edit began shows. */
function whereOf(series: string | null): string {
  if (series === null) return 'All series'
  const list = queryClient.getQueryData<SeriesSummary[]>(seriesListKey)
  return list?.find((entry) => entry.id === series)?.title ?? series
}

type Stored = { value: unknown; owner: DraftOwner<unknown> }

// Unsaved edits on the series home, by editor and series. Kept outside the editors, so leaving
// them (another tab, another series, a chapter, Settings) loses nothing: they come back as they
// were left, still unsaved. No entry means nothing is being edited.
const useDrafts = create<{ drafts: Record<string, Stored> }>(() => ({ drafts: {} }))

/** An editor's unsaved draft: in the series home's store under `key`, or only in the component with
 * `key` null. Undefined while nothing is being edited. `owner` is kept with a stored draft, as it
 * stands at the latest edit. */
export function useDraft<T>(
  key: string | null,
  owner: DraftOwner<T>,
): [T | undefined, (update: (draft: T | undefined) => T | undefined) => void] {
  const [local, setLocal] = useState<T>()
  const stored = useDrafts((state) =>
    key ? (state.drafts[key]?.value as T | undefined) : undefined,
  )
  const latest = useRef(owner)
  latest.current = owner
  const set = useCallback(
    (update: (draft: T | undefined) => T | undefined) => {
      if (!key) {
        setLocal(update)
        return
      }
      useDrafts.setState((state) => {
        const drafts = { ...state.drafts }
        const next = update(drafts[key]?.value as T | undefined)
        if (next === undefined) delete drafts[key]
        else drafts[key] = { value: next, owner: latest.current as DraftOwner<unknown> }
        return { drafts }
      })
    },
    [key],
  )
  return [key ? stored : local, set]
}

/** Whether the draft under `key` has unsaved changes, for the dot on its editor's tab. */
export function useUnsaved(key: string): boolean {
  return useDrafts((state) => key in state.drafts)
}

export type Unsaved = { key: string; where: string; editor: string }

/** Every unsaved draft, in the order the edits began. */
export function unsavedDrafts(): Unsaved[] {
  return Object.entries(useDrafts.getState().drafts).map(([key, { owner }]) => ({
    key,
    where: whereOf(owner.series),
    editor: owner.editor,
  }))
}

/** Saves every unsaved draft in turn, as its editor's Save does, and drops each once it's saved.
 * Stops at the first that fails, which keeps its draft, and answers which and why; null when all
 * are saved. */
export async function saveAllDrafts(): Promise<string | null> {
  for (const [key, { value, owner }] of Object.entries(useDrafts.getState().drafts)) {
    try {
      await owner.save(value)
    } catch (error) {
      return `${whereOf(owner.series)}, ${owner.editor}: ${error instanceof Error ? error.message : String(error)}`
    }
    useDrafts.setState((state) => {
      // An edit made while it saved stays unsaved.
      if (state.drafts[key]?.value !== value) return state
      const { [key]: _saved, ...drafts } = state.drafts
      return { drafts }
    })
  }
  return null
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
