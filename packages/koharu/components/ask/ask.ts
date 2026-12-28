'use client'

import { useQuery } from '@tanstack/react-query'
import { create } from 'zustand'

import { pageKey, pagesKey, projectKey, refresh, useProject } from '@/lib/queries'
import {
  commands,
  type Ask,
  type EntityId,
  type PreviewPiece,
  type SendModel,
  type Setup,
  type Turn,
  type VersionLine,
} from '@koharu/bridge/protocol'

import { chapterTagsKey } from '../chapter/api'
import { chapterSendKey, spendKey } from '../chapter/send'
import { errorText } from '../series/format'

const linesKey = ['cfmt-ask-lines'] as const
const asksKey = ['cfmt-asks'] as const
const estimateKey = ['cfmt-ask-estimate'] as const

/** The ask open in the tab: its chapter (`<series>/<chapter>`), its saved ID once it has a thread,
 * its setup and its thread. */
export type OpenAsk = { chapter: string; id: string | null; setup: Setup; turns: Turn[] }

/** A version shown on the page while its card is pointed at, never written. */
export type Preview = { key: string; version: number; pieces: PreviewPiece[] }

type AskState = {
  /** The Ask tab is the one showing, so the page shows the ask's lines. */
  shown: boolean
  /** The model picked for Ask, apart from Send's; null until the user picks one. */
  model: SendModel | null
  open: OpenAsk | null
  /** When the running call started, in milliseconds. */
  started: number | null
  error: string | null
  preview: Preview | null
  /** A question a starter or *More like this* asked, for the composer to send. */
  queued: string | null
}

// Kept outside the tab, so a call keeps going and the thread stays when the tab is switched.
export const useAskState = create<AskState>(() => ({
  shown: false,
  model: null,
  open: null,
  started: null,
  error: null,
  preview: null,
  queued: null,
}))

/** A new ask in the tab about `layers` of `chapter`, every one to rewrite. */
export function newAsk(chapter: string, layers: EntityId[], seriesText: boolean) {
  useAskState.setState({
    open: {
      chapter,
      id: null,
      setup: {
        lines: layers.map((layer) => ({ layer, rewrite: true })),
        series_text: seriesText,
        page_image: false,
      },
      turns: [],
    },
    error: null,
    preview: null,
  })
}

const opened = (chapter: string, ask: Ask): OpenAsk => ({
  chapter,
  id: ask.id,
  setup: ask.setup,
  turns: ask.turns,
})

/** An earlier ask of the chapter, back in the tab. Its failure is the caller's to show. */
export async function openEarlier(chapter: string, id: string) {
  const ask = await commands.openAsk(id)
  useAskState.setState({ open: opened(chapter, ask), error: null, preview: null })
}

export function setSetup(setup: Setup) {
  useAskState.setState((state) => (state.open ? { open: { ...state.open, setup } } : {}))
}

/** The open ask's lines as Koharu holds them now: free, and asked again on every change. */
export function useAskLines(setup: Setup | null) {
  const project = useProject().data
  return useQuery({
    queryKey: [...linesKey, project?.name ?? null, project?.revision ?? null, setup],
    queryFn: () => commands.getAskLines(setup!),
    enabled: Boolean(project && setup && setup.lines.length > 0),
    placeholderData: (previous) => previous,
    retry: false,
  })
}

/** The chapter's asks, for Earlier asks. */
export function useAsks(enabled: boolean) {
  const project = useProject().data
  return useQuery({
    queryKey: [...asksKey, project?.name ?? null],
    queryFn: () => commands.listAsks(),
    enabled: Boolean(project) && enabled,
    staleTime: 0,
  })
}

/** Whether `model` reads images, and why not: the page switch is greyed out for one that doesn't.
 * Free: OpenRouter's public list, or the server on this PC. */
export function useReadsImages(model: SendModel, loaded?: boolean) {
  return useQuery({
    queryKey: ['cfmt-reads-images', model.source, model.model, loaded ?? null],
    queryFn: () => commands.sendModelReadsImages(model),
    enabled: Boolean(model.model.trim()),
    // Not for good: a server on this PC that didn't answer may have started since.
    staleTime: 30_000,
    retry: false,
  })
}

/** What the next question would cost, and the page's share of it. Free, as Send's estimate is; the question's few words don't
 * change it enough to ask on every key, so it's asked again on what changes it: the model, the
 * setup and the thread. */
export function useAskEstimate(model: SendModel, open: OpenAsk | null) {
  const project = useProject().data
  return useQuery({
    queryKey: [
      ...estimateKey,
      project?.name ?? null,
      project?.revision ?? null,
      model.source,
      model.model,
      open?.setup ?? null,
      open?.id ?? null,
      open?.turns.length ?? 0,
    ],
    queryFn: () => commands.estimateAsk(model, open!.setup, open!.id, ''),
    enabled: Boolean(project && open && model.model.trim()),
    staleTime: 10 * 60_000,
    retry: false,
  })
}

/** Asks `question` about the open ask: paid on OpenRouter and a provider's key, free on this PC. It
 * shares Send's slot and Stop. The thread comes back with the question and the reply. */
export async function askQuestion(question: string, capUsd: number, model: SendModel) {
  const { open, started } = useAskState.getState()
  if (!open || started !== null) return
  useAskState.setState({ started: Date.now(), error: null })
  try {
    const ask = await commands.ask(capUsd, model, open.setup, open.id, question)
    // Only if the tab still shows this ask.
    useAskState.setState((state) =>
      state.open?.chapter === open.chapter && state.open.id === open.id
        ? { open: opened(open.chapter, ask) }
        : {},
    )
  } catch (error) {
    useAskState.setState({ error: errorText(error) })
    throw error
  } finally {
    useAskState.setState({ started: null })
    await refresh(asksKey, spendKey)
  }
}

/** After a write or an undo: the page, the tags and Send's counts. */
const refreshChapter = () =>
  refresh(projectKey, pagesKey, pageKey, chapterTagsKey, chapterSendKey, linesKey, asksKey)

/** Writes `english`, the reply at `reply`'s version `version` as the user used it, over whatever
 * its lines hold, as one undo step. */
export async function writeVersion(
  reply: number,
  version: number,
  english: VersionLine[],
): Promise<void> {
  const open = useAskState.getState().open
  if (!open?.id) return
  useAskState.setState({ preview: null, error: null })
  try {
    const used = await commands.useVersion(open.id, reply, version, english)
    useAskState.setState({ open: opened(open.chapter, used.ask) })
  } catch (error) {
    useAskState.setState({ error: errorText(error) })
  } finally {
    await refreshChapter()
  }
}

/** Takes back the write at `turn` as History's *Undo just this* does. Says why when a later change
 * edited the same lines again. */
export async function undoWrite(turn: number, revision: number): Promise<void> {
  const open = useAskState.getState().open
  if (!open?.id) return
  useAskState.setState({ error: null })
  try {
    const reverted = await commands.revert(revision)
    if (reverted.kind === 'conflict') {
      useAskState.setState({
        error: `Can't undo just this: a later change edited the same lines again (${reverted.reason}). History can restore an earlier point.`,
      })
      return
    }
    const ask = await commands.setAskUndone(open.id, turn)
    useAskState.setState({ open: opened(open.chapter, ask) })
  } catch (error) {
    useAskState.setState({ error: errorText(error) })
  } finally {
    await refreshChapter()
  }
}

/** Shows `english` on the page as it would be lettered, until [`endPreview`]. A preview that
 * fails shows nothing: the card still says what it is. */
export async function preview(key: string, version: number, run: string, english: VersionLine[]) {
  useAskState.setState({ preview: { key, version, pieces: [] } })
  try {
    const pieces = await commands.previewVersion(run, english)
    useAskState.setState((state) =>
      state.preview?.key === key ? { preview: { key, version, pieces } } : {},
    )
  } catch {
    useAskState.setState((state) => (state.preview?.key === key ? { preview: null } : {}))
  }
}

export function endPreview(key: string) {
  useAskState.setState((state) => (state.preview?.key === key ? { preview: null } : {}))
}
