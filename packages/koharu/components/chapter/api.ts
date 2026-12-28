'use client'

import { useQuery } from '@tanstack/react-query'
import { useEffect, useState } from 'react'
import { create } from 'zustand'

import { call } from '@/lib/backend'
import {
  pageKey,
  pagesKey,
  preparedPageKey,
  projectKey,
  queryClient,
  refresh,
  useProject,
} from '@/lib/queries'
import { shortcutKey, useKoharuStore } from '@/lib/store'
import { showCanvasPage } from '@koharu/bridge/canvas'
import {
  commands,
  type Block,
  type CanvasPagePreparation,
  type ChapterTags,
  type Check,
  type EntityId,
  type LineEdit,
  type LineFlag,
  type ProjectInfo,
  type TagEdit,
} from '@koharu/bridge/protocol'

import { remember, remembered } from '../series/api'
import { applyEdit, FLAG_KINDS, matches, type Filter, type FlagKind } from './tags'

export const chapterTagsKey = ['cfmt-chapter-tags'] as const

// Every edit to the project, ours and upstream's (undo included), moves its revision on and
// refreshes the project query, so a key with the revision in it is never stale.
export function useChapterTags() {
  const project = useProject().data
  const name = project?.name ?? null
  return useQuery({
    queryKey: [...chapterTagsKey, name, project?.revision ?? null],
    queryFn: () => call(commands.getChapterTags),
    enabled: Boolean(project),
    gcTime: 10_000,
    placeholderData: (previous, previousQuery) =>
      previousQuery?.queryKey[1] === name ? previous : undefined,
  })
}

/** A block's box cut from the original art, as an image URL, for Review. Keyed by
 * the revision, since an edit can move the box; while the next one loads, the last one stays. Not
 * through `call`: the crop's place says when there's no box. */
export function useBlockCrop(layer: EntityId) {
  const revision = useProject().data?.revision ?? null
  const crop = useQuery({
    queryKey: ['cfmt-block-crop', layer, revision],
    queryFn: async () => new Uint8Array(await commands.getBlockCrop(layer)),
    gcTime: 10_000,
    retry: false,
    placeholderData: (previous) => previous,
  })
  const [url, setUrl] = useState<string | null>(null)
  useEffect(() => {
    if (!crop.data) return
    const made = URL.createObjectURL(new Blob([crop.data.buffer], { type: 'image/webp' }))
    setUrl(made)
    return () => URL.revokeObjectURL(made)
  }, [crop.data])
  return { url: crop.isError ? null : url, loading: crop.isPlaceholderData, error: crop.isError }
}

/** The open chapter's tags as the screen has them now, for stepping from block to block. */
export function cachedChapterTags(): ChapterTags | null {
  const project = queryClient.getQueryData<ProjectInfo | null>(projectKey)
  if (!project) return null
  // The newest revision with data: right after an edit, the new revision is still loading.
  const loaded = queryClient
    .getQueriesData<ChapterTags | null>({ queryKey: chapterTagsKey })
    .filter(([key, data]) => key[1] === project.name && data)
    .sort(([left], [right]) => Number(left[2] ?? -1) - Number(right[2] ?? -1))
  return loaded.at(-1)?.[1] ?? null
}

export function inReadingOrder(chapter: ChapterTags): Block[] {
  return chapter.pages.flatMap((page) => page.blocks)
}

/** The selected layers that are text blocks, in reading order. */
export function selectedBlocks(chapter: ChapterTags, selected: EntityId[]): Block[] {
  return inReadingOrder(chapter).filter((block) => selected.includes(block.layer))
}

let tagging: Promise<unknown> = Promise.resolve()

/** Applies `edits` to each layer's tags as one undo step. Changes run one after another, so a
 * quick second key can't land before the first, and show at once. */
export function tagBlocks(layers: EntityId[], edits: TagEdit[]): Promise<void> {
  if (!layers.length || !edits.length) return Promise.resolve()
  queryClient.setQueriesData<ChapterTags | null>({ queryKey: chapterTagsKey }, (chapter) =>
    chapter
      ? {
          ...chapter,
          pages: chapter.pages.map((page) => ({
            ...page,
            blocks: page.blocks.map((block) =>
              layers.includes(block.layer)
                ? { ...block, tagged: true, tags: edits.reduce(applyEdit, block.tags) }
                : block,
            ),
          })),
        }
      : chapter,
  )
  const run = tagging.then(() => call(commands.setBlockTags, layers, edits))
  tagging = run.catch(() => undefined)
  // A failed change still refreshes, which takes back what was shown.
  return run.then(
    () => refresh(projectKey, pageKey),
    () => refresh(projectKey, pageKey),
  )
}

/** Marks every line of the chapter reviewed but the flagged ones, as one undo step. Queued
 * behind any tagging still on its way, so it reads the lines as the window shows them. */
export function reviewChapter(): Promise<void> {
  const run = tagging.then(() => call(commands.reviewChapter))
  tagging = run.catch(() => undefined)
  return run.then(
    () => refresh(projectKey, pageKey),
    () => refresh(projectKey, pageKey),
  )
}

/** Leaves the user's note from Read mode on a block, in place of the one it has, as one undo
 * step. Rejects when it fails, after the error toast. */
export async function leaveNote(layer: EntityId, note: string): Promise<void> {
  try {
    await call(commands.leaveBlockNote, layer, note)
  } finally {
    await refresh(projectKey, pageKey)
  }
}

/** Clears one of a block's flags as one undo step. */
export function clearFlag(layer: EntityId, flag: LineFlag): Promise<void> {
  return call(commands.clearBlockFlag, layer, flag).then(
    () => refresh(projectKey, pageKey),
    () => refresh(projectKey, pageKey),
  )
}

/** Answers a block's flag of `check` *Not a problem* as one undo step: the check raises it
 * again once the line's Japanese or English changes. */
export function answerFlag(layer: EntityId, check: Check): Promise<void> {
  return call(commands.answerBlockFlag, layer, check).then(
    () => refresh(projectKey, pageKey),
    () => refresh(projectKey, pageKey),
  )
}

/** Saves lines typed in Review's list as the user's, as one undo step with the line checks,
 * through the same batch edit as find and replace. It resolves once the chapter's lines are read
 * again, so the list shows the saved text and flags without going back to the old ones between.
 * Rejects when it fails, after the error toast. */
export async function editLines(edits: LineEdit[]): Promise<void> {
  if (!edits.length) return
  await call(commands.applyLineEdits, edits, 'review')
  await refresh(projectKey, pagesKey, pageKey)
  const project = queryClient.getQueryData<ProjectInfo | null>(projectKey)
  if (!project) return
  // The same key as `useChapterTags`, so this waits on its fetch rather than making another.
  await queryClient.fetchQuery({
    queryKey: [...chapterTagsKey, project.name, project.revision],
    queryFn: () => call(commands.getChapterTags),
  })
}

let going = 0

/** Selects a block, or `layers` on its page, turning to its page first as the page rail does. */
export function goToBlock(block: Block, layers: EntityId[] = [block.layer]): void {
  goToPage(block.page, layers)
}

/** Selects a text layer of the open chapter. One that's gone opens `page` instead, if given. */
export function goToLayer(layer: EntityId, page?: EntityId): void {
  const chapter = cachedChapterTags()
  const block = chapter && inReadingOrder(chapter).find((block) => block.layer === layer)
  if (block) goToBlock(block)
  else if (page) goToPage(page)
}

/** Turns to `page`, as the page rail does, and selects `layers` on it. */
export function goToPage(page: EntityId, layers: EntityId[] = []): void {
  const store = useKoharuStore.getState()
  const project = queryClient.getQueryData<ProjectInfo | null>(projectKey)
  const request = ++going
  if (!project || project.active_page === page) {
    store.selectLayers(layers)
    return
  }
  const prepared = queryClient.getQueryData<CanvasPagePreparation>(preparedPageKey(page))
  const activated = showCanvasPage(page, project.revision)
  const synchronize = () => {
    if (going !== request) return
    if (activated && prepared?.revision === project.revision) {
      queryClient.setQueryData(projectKey, { ...project, active_page: page })
      queryClient.setQueryData(pageKey, prepared.page)
    }
    store.selectPages([page])
    store.selectLayers(layers)
    void call(commands.selectPage, page)
      .then((selection) => {
        if (going !== request) return
        queryClient.setQueryData(projectKey, selection.project)
        queryClient.setQueryData(pageKey, selection.page)
      })
      .catch(() => undefined)
  }
  if (activated) requestAnimationFrame(() => window.setTimeout(synchronize, 0))
  else synchronize()
}

/** The next or previous block the filter shows, in reading order, across pages. `filter` stands in
 * for the one Review shows: F steps through the flagged lines from any filter. */
export function step(delta: 1 | -1, filter: Filter = useChapterView.getState().filter): void {
  const chapter = cachedChapterTags()
  if (!chapter) return
  const order = inReadingOrder(chapter)
  if (!order.length) return
  const kind = useChapterView.getState().flagKind
  const selected = useKoharuStore.getState().selectedLayers
  const indexes = order.flatMap((block, index) => (selected.includes(block.layer) ? [index] : []))
  let from: number
  if (indexes.length) {
    from = delta > 0 ? Math.max(...indexes) : Math.min(...indexes)
  } else {
    // Nothing selected: start from the page on screen.
    const active = queryClient.getQueryData<ProjectInfo | null>(projectKey)?.active_page
    const first = order.findIndex((block) => block.page === active)
    from = first < 0 ? (delta > 0 ? -1 : 0) : delta > 0 ? first - 1 : first
  }
  for (let offset = 1; offset <= order.length; offset++) {
    const index = (((from + delta * offset) % order.length) + order.length) % order.length
    const block = order[index]
    if (block && matches(block, filter, kind)) {
      // Back on the one line selected: there's nowhere else to go.
      if (selected.length === 1 && selected[0] === block.layer) break
      useChapterView.setState({ nowhere: null })
      goToBlock(block)
      return
    }
  }
  // Said where the stepping was asked from, rather than doing nothing.
  useChapterView.setState({
    nowhere: { filter, kind: filter === 'flagged' ? kind : null, from: selected },
  })
}

// A selection of many blocks stays on one page, the one the canvas and Properties show.

let anchor: EntityId | null = null

/** The page's blocks from the selection's anchor to `target`, in reading order: Shift+click on the
 * page, as Properties selects a range. The anchor is where the last range started, or else
 * the first block selected. Null when `target` isn't a block of the open chapter or nothing on its
 * page is selected to start from. */
export function blockRange(target: EntityId, selected: EntityId[]): EntityId[] | null {
  const page = cachedChapterTags()?.pages.find((entry) =>
    entry.blocks.some((block) => block.layer === target),
  )
  if (!page) return null
  const onPage = (layer: EntityId | null) => page.blocks.some((block) => block.layer === layer)
  const start =
    anchor && selected.includes(anchor) && onPage(anchor)
      ? anchor
      : (selected.find((layer) => onPage(layer)) ?? null)
  if (!start) return null
  anchor = start
  const from = page.blocks.findIndex((block) => block.layer === start)
  const to = page.blocks.findIndex((block) => block.layer === target)
  return page.blocks.slice(Math.min(from, to), Math.max(from, to) + 1).map((block) => block.layer)
}

/** Adds the next or previous block the filter shows on the page to the selection: Shift+Alt+↑/↓
 * (the user's call). With nothing selected it steps instead. */
export function grow(delta: 1 | -1): void {
  const chapter = cachedChapterTags()
  if (!chapter) return
  const selected = useKoharuStore.getState().selectedLayers
  const page = chapter.pages.find((entry) =>
    entry.blocks.some((block) => selected.includes(block.layer)),
  )
  if (!page) {
    step(delta)
    return
  }
  const indexes = page.blocks.flatMap((block, index) =>
    selected.includes(block.layer) ? [index] : [],
  )
  const { filter, flagKind } = useChapterView.getState()
  for (
    let index = (delta > 0 ? Math.max(...indexes) : Math.min(...indexes)) + delta;
    index >= 0 && index < page.blocks.length;
    index += delta
  ) {
    const block = page.blocks[index]
    if (block && !selected.includes(block.layer) && matches(block, filter, flagKind)) {
      useKoharuStore.getState().selectLayers([...selected, block.layer])
      return
    }
  }
}

// A dropdown's or menu's button while its list is closed: it keeps the focus after the list closes,
// and would open the list again on ↑/↓. An input that opens a list isn't one.
const CLOSED_TRIGGER = '[aria-haspopup]:not(input):not([aria-expanded="true"])'

// What keeps its own arrow keys: text fields, and dropdowns, menus and lists while focused or open.
/** Fields and controls that take the keyboard themselves, which page and block keys leave alone. */
export const FIELDS =
  'input, textarea, select, [contenteditable=""], [contenteditable="true"], [role="combobox"], [role="listbox"], [role="option"], [role="menu"], [role="menuitem"], [role="menuitemcheckbox"], [role="slider"], [role="spinbutton"]'

/** While `enabled`, which the Chapter tab makes true for an open chapter, selection or none, ↑ and
 * ↓ step as Previous and Next do, if no field has the focus. Alt+↑/↓
 * step from inside a field too, after it gives up the focus, so what was typed is saved first
 * (the user's calls), and Shift+Alt+↑/↓ add the next or previous block to the selection.
 * A dropdown moves through its options only while its list is open: closed, its button gives up
 * the focus and ↑/↓ step.
 * F and Shift+F step through the flagged lines. Never from a dialog. Upstream binds no arrow
 * key on the canvas, so nothing is taken from it. */
export function useArrowSteps(enabled: boolean): void {
  useEffect(() => {
    if (!enabled) return
    const arrow = (event: KeyboardEvent) =>
      (event.key === 'ArrowUp' || event.key === 'ArrowDown') &&
      !event.ctrlKey &&
      !event.metaKey &&
      !document.activeElement?.closest('[role="dialog"], [role="alertdialog"]')
    // Alt+↑/↓ are taken in the capture phase, before an open dropdown moves inside itself with
    // them. The dropdown closes as the block's form is mounted again for the next block.
    const onAltArrow = (event: KeyboardEvent) => {
      if (!event.altKey || !arrow(event)) return
      event.preventDefault()
      event.stopPropagation()
      const focused = document.activeElement
      if (focused instanceof HTMLElement && focused.closest(FIELDS)) focused.blur()
      const delta = event.key === 'ArrowDown' ? 1 : -1
      if (event.shiftKey) grow(delta)
      else step(delta)
    }
    // Plain ↑/↓ on a closed dropdown's button, taken before the button opens its list with them.
    const onClosedDropdown = (event: KeyboardEvent) => {
      if (event.altKey || event.shiftKey || !arrow(event)) return
      const focused = document.activeElement
      if (!(focused instanceof HTMLElement) || !focused.matches(CLOSED_TRIGGER)) return
      event.preventDefault()
      event.stopPropagation()
      focused.blur()
      step(event.key === 'ArrowDown' ? 1 : -1)
    }
    // Plain ↑/↓ come last, so any field, list or menu that handled them keeps them.
    const onArrow = (event: KeyboardEvent) => {
      if (event.altKey || event.shiftKey || event.defaultPrevented || !arrow(event)) return
      const focused = document.activeElement
      if (focused instanceof HTMLElement && focused.closest(FIELDS)) return
      event.preventDefault()
      step(event.key === 'ArrowDown' ? 1 : -1)
    }
    // F and Shift+F: the next and previous flagged line, by the Flagged filter's kind, from any
    // filter (the user's call). Left to a tool that's been given F as its key.
    const onFlag = (event: KeyboardEvent) => {
      if (shortcutKey(event) !== 'f' || event.altKey || event.ctrlKey || event.metaKey) return
      if (event.defaultPrevented || event.repeat) return
      // The original page's key works in Read mode alone, so it takes nothing here.
      const { original: _, ...taken } = useKoharuStore.getState().shortcuts
      if (Object.values(taken).includes('f')) return
      const focused = document.activeElement
      if (focused instanceof HTMLElement && focused.closest(`${FIELDS}, [role="dialog"]`)) return
      event.preventDefault()
      step(event.shiftKey ? -1 : 1, 'flagged')
    }
    window.addEventListener('keydown', onAltArrow, { capture: true })
    window.addEventListener('keydown', onClosedDropdown, { capture: true })
    window.addEventListener('keydown', onArrow)
    window.addEventListener('keydown', onFlag)
    return () => {
      window.removeEventListener('keydown', onAltArrow, { capture: true })
      window.removeEventListener('keydown', onClosedDropdown, { capture: true })
      window.removeEventListener('keydown', onArrow)
      window.removeEventListener('keydown', onFlag)
    }
  }, [enabled])
}

/** Marks the selected blocks reviewed and goes on to the next one. */
export function review(): void {
  const chapter = cachedChapterTags()
  if (!chapter) return
  const blocks = selectedBlocks(chapter, useKoharuStore.getState().selectedLayers)
  const unreviewed = blocks.filter((block) => !block.tags.reviewed).map((block) => block.layer)
  void tagBlocks(unreviewed, [{ reviewed: true }])
  step(1)
}

const FILTER = 'koharu-fork.chapter.filter'
const FLAG_KIND = 'koharu-fork.chapter.flag-kind'
const STEP = 'koharu-fork.chapter.step'
const NUMBERS = 'koharu-fork.chapter.numbers'
const HISTORY = 'koharu-fork.chapter.history'

/** The Chapter tab's steps, one open at a time. */
export type ChapterStep = 'review' | 'send' | 'write'

/** A step that found no other line to go to: by what it stepped, and the selection it was asked
 * from, so the notice goes once the selection moves. */
export type Nowhere = { filter: Filter; kind: FlagKind | null; from: EntityId[] }

/** Review's filter, the one the Chapter tab's Review and Properties' stepping bar both show and set,
 * with the rest of the Chapter tab's view. */
type ChapterView = {
  filter: Filter
  setFilter: (filter: Filter) => void
  /** Which flags the Flagged filter and F show, or all of them with null. */
  flagKind: FlagKind | null
  setFlagKind: (kind: FlagKind | null) => void
  /** The last step's, when it had nowhere to go; cleared by a step that goes, or a new filter. */
  nowhere: Nowhere | null
  /** The open step, or null with all of them closed. */
  open: ChapterStep | null
  setOpen: (open: ChapterStep | null) => void
  /** Whether the History under the steps is open, whatever step is. */
  history: boolean
  setHistory: (history: boolean) => void
  /** Whether the canvas shows each block's number in reading order. */
  numbers: boolean
  setNumbers: (numbers: boolean) => void
}

export const useChapterView = create<ChapterView>((set) => ({
  filter:
    (['all', 'unreviewed', 'flagged'] as const).find((f) => f === remembered(FILTER)) ?? 'all',
  setFilter: (filter) => {
    remember(FILTER, filter)
    set({ filter, nowhere: null })
  },
  flagKind: FLAG_KINDS.find((entry) => entry.kind === remembered(FLAG_KIND))?.kind ?? null,
  setFlagKind: (flagKind) => {
    remember(FLAG_KIND, flagKind)
    set({ flagKind, nowhere: null })
  },
  nowhere: null,
  open:
    remembered(STEP) === 'none'
      ? null
      : ((['review', 'send', 'write'] as const).find((s) => s === remembered(STEP)) ?? 'review'),
  setOpen: (open) => {
    remember(STEP, open ?? 'none')
    set({ open })
  },
  history: remembered(HISTORY) === 'open',
  setHistory: (history) => {
    remember(HISTORY, history ? 'open' : null)
    set({ history })
  },
  numbers: remembered(NUMBERS) === 'on',
  setNumbers: (numbers) => {
    remember(NUMBERS, numbers ? 'on' : null)
    set({ numbers })
  },
}))

/** The line pointed at in Review's list, which the canvas outlines. Its own store, so a
 * hover re-renders the outline alone, not the list. */
export const useHoveredLine = create<{ layer: EntityId | null }>(() => ({ layer: null }))
