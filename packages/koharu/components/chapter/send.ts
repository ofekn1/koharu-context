'use client'

import { useQuery } from '@tanstack/react-query'
import { create } from 'zustand'

import { call } from '@/lib/backend'
import { pageKey, projectKey, queryClient, refresh, useProject } from '@/lib/queries'
import {
  commands,
  type ChapterSend,
  type EntityId,
  type GlossaryEntry,
  type KeyInfo,
  type ModelSwitches,
  type RunSummary,
  type SendDone,
  type SendModel,
  type Source,
} from '@koharu/bridge/protocol'
import { toast } from '@koharu/ui/components/toast'

import { errorText, when } from '../series/format'
import { chapterTagsKey, useChapterView } from './api'

export const chapterSendKey = ['cfmt-chapter-send'] as const
const estimateKey = ['cfmt-send-estimate'] as const
const modelsKey = ['cfmt-send-models'] as const
// Under the models' key, so showing or hiding a model, which can clear the default, asks again.
const defaultModelKey = [...modelsKey, 'default'] as const
const switchesKey = ['cfmt-send-model-switches'] as const
export const spendKey = ['cfmt-openrouter-spend'] as const
const planKey = ['cfmt-write-plan'] as const

// An error shows once: in the tab where it has a place, and as `call`'s app-wide toast where it
// doesn't. So the reads and the commands whose panel prints the failure use the commands directly,
// and only the ones with nowhere to say it (Stop, Not a name) go through `call`.

/** What the Chapter tab shows about Send: free, from the project and the runs folder. Keyed by the
 * revision, as the tags are, so a write or an undo shows at once. */
export function useChapterSend() {
  const project = useProject().data
  return useQuery({
    queryKey: [...chapterSendKey, project?.name ?? null, project?.revision ?? null],
    queryFn: () => commands.getChapterSend(),
    enabled: Boolean(project),
    placeholderData: (previous, previousQuery) =>
      previousQuery?.queryKey[1] === project?.name ? previous : undefined,
  })
}

/** Free: OpenRouter's public price list, or nothing for a model on this PC. Asked again when the
 * model, the number of lines sent, the characters and terms picked or the who's who setting
 * change, not on every tag. Koharu reads that setting itself: `whosWho` is here only so a change
 * to it asks again. */
export function useSendEstimate(
  sent: number | undefined,
  model: SendModel,
  glossary: string[],
  whosWho: boolean,
) {
  const name = useProject().data?.name ?? null
  return useQuery({
    queryKey: [
      ...estimateKey,
      name,
      sent ?? null,
      model.source,
      model.model,
      glossary.join(' '),
      whosWho,
    ],
    queryFn: () => commands.estimateChapterSend(model, glossary),
    enabled: Boolean(name) && sent !== undefined && sent > 0 && Boolean(model.model.trim()),
    staleTime: 10 * 60_000,
    retry: false,
  })
}

/** The picker's models, as the user chose them in *Choose models*: Send's own and the others
 * that passed the harness's bar, any other OpenRouter model turned on, then what LM Studio and Ollama have on this
 * PC and the Gemini key lists, but the ones turned off. Free; asked again each time the tab opens,
 * as upstream's model list is. */
export function useSendModels() {
  return useQuery({
    queryKey: modelsKey,
    queryFn: () => commands.listSendModels(),
    staleTime: 0,
    retry: false,
  })
}

/** The model the picker starts on in Send and Ask, saved with *Set as default*, while the picker
 * shows it; null starts on Send's own. */
export function useDefaultSendModel() {
  return useQuery({
    queryKey: defaultModelKey,
    queryFn: () => commands.getDefaultSendModel(),
    staleTime: 0,
    retry: false,
  })
}

/** Saves `model`, with its effort, as the one the picker starts on; a failed save `call` reports. */
export async function setDefaultModel(model: SendModel): Promise<void> {
  try {
    await call(commands.setDefaultSendModel, model)
  } catch {
    // Reported by `call`; the default stays as it was.
  } finally {
    await queryClient.invalidateQueries({ queryKey: defaultModelKey })
  }
}

/** Every model the picker could show, each with whether it does, while *Choose models* is open.
 * Free: OpenRouter's public list and the servers are asked what they have. */
export function useModelSwitches(open: boolean) {
  return useQuery({
    queryKey: switchesKey,
    queryFn: () => commands.listModelSwitches(),
    enabled: open,
    staleTime: 0,
    retry: false,
  })
}

/** Shows or hides a model in the picker, at once in the list, then as Koharu saved it: a failed
 * save, which `call` reports, turns the switch back. */
export async function setModelShown(model: SendModel, shown: boolean): Promise<void> {
  const flip = (to: boolean) =>
    queryClient.setQueryData<ModelSwitches>(
      switchesKey,
      (listed) =>
        listed && {
          ...listed,
          switches: listed.switches.map((entry) =>
            entry.choice.model.source === model.source && entry.choice.model.model === model.model
              ? { ...entry, shown: to }
              : entry,
          ),
        },
    )
  flip(shown)
  try {
    await call(commands.setSendModelShown, model, shown)
  } catch {
    flip(!shown)
  } finally {
    await queryClient.invalidateQueries({ queryKey: modelsKey })
  }
}

/** `cfmt::send::EFFORTS`. */
export const EFFORTS = ['none', 'low', 'medium', 'high', 'xhigh', 'max'] as const
/** `cfmt::send::OFF`: the effort that turns reasoning off. */
export const OFF = 'none'

/** An effort as the picker names it. */
export const effortName = (effort: string) => (effort === OFF ? 'off' : effort)

/** Whether the picker offers Off for `model`: its source says it can stop reasoning. Free:
 * OpenRouter's public list, or the server on this PC. */
export function useTurnsOff(model: SendModel, loaded?: boolean) {
  return useQuery({
    queryKey: ['cfmt-send-turns-off', model.source, model.model, loaded ?? null],
    queryFn: () => commands.sendModelTurnsOff(model),
    enabled: Boolean(model.model.trim()),
    staleTime: Infinity,
    retry: false,
  })
}

/** On a server on this PC: LM Studio, or whatever answers at the OpenAI-compatible provider. */
export const isLocal = (model: SendModel) =>
  model.source === 'lm_studio' || model.source === 'ollama'

/** The hosted APIs on the user's own keys, as upstream's providers are named, in the order the
 * picker lists them (`cfmt::llm::Hosted`). */
export const HOSTED = {
  gemini: 'Gemini',
  open_ai: 'OpenAI',
  claude: 'Claude',
  grok: 'Grok',
  deep_seek: 'DeepSeek',
  mini_max: 'MiniMax',
} as const satisfies Partial<Record<Source, string>>

export type HostedSource = keyof typeof HOSTED

/** The hosted API `model` runs on, on the user's key; null on OpenRouter or this PC. */
export const hostedName = (model: SendModel): string | null =>
  model.source in HOSTED ? HOSTED[model.source as HostedSource] : null

/** A whole-chapter run's kind before its model, as `cfmt::send::SendModel::variant` names it: the
 * runs Write lists. */
const KINDS = ['send', 'send-about-style', 'send-glossary', 'send-glossary-about-style'] as const

/** A run's model, as its variant names it after its kind: null for Send's own model. */
export function runModel(variant: string): string | null {
  const kind = KINDS.find((kind) => variant === kind || /^[@+]/.test(variant.slice(kind.length)))
  const rest = kind ? variant.slice(kind.length).replace(/^@/, '') : ''
  return rest || null
}

/** The OpenRouter key's own limit and its spend this month, asked only while an OpenRouter model is
 * picked. Free: it calls no model. */
export function useOpenRouterSpend(enabled: boolean) {
  return useQuery({
    queryKey: spendKey,
    queryFn: () => commands.getOpenrouterSpend(),
    enabled,
    staleTime: 60_000,
    retry: false,
  })
}

export function useWritePlan(run: string | null) {
  const project = useProject().data
  return useQuery({
    queryKey: [...planKey, project?.name ?? null, project?.revision ?? null, run],
    queryFn: () => commands.planChapterWrite(run ?? ''),
    enabled: Boolean(project && run),
  })
}

type SendState = {
  /** When the running Send started, in milliseconds. */
  started: number | null
  /** The chapter (`<series>/<chapter>`) the last Send was of, whose result `done` or `error` is. */
  sentChapter: string | null
  done: SendDone | null
  error: string | null
  /** The run the write panel shows. */
  run: string | null
  /** Text layers the user typed the line of and ticked, so the write replaces them. */
  overwrite: EntityId[]
  /** The line of that run last gone to from its list of lines, where the list opens again. */
  readTo: EntityId | null
  /** The model picked for the next Send; null until the user picks one, which means Send's own. */
  model: SendModel | null
  /** How the glossary pick differs from what comes up in the chapter, for the chapter it was made
   * on: all of it, and the boxes changed by hand. Kept as changes, so an entry added since follows
   * the default. */
  glossary: { chapter: string; all: boolean; changed: Record<string, boolean> } | null
  setRun: (run: string | null) => void
  tick: (layer: EntityId, on: boolean) => void
  pick: (model: SendModel) => void
}

// Kept outside the tab, so a Send keeps going and shows its result when the tab is switched.
export const useSendState = create<SendState>((set) => ({
  started: null,
  sentChapter: null,
  done: null,
  error: null,
  run: null,
  overwrite: [],
  readTo: null,
  model: null,
  glossary: null,
  setRun: (run) => set({ run, overwrite: [], readTo: null }),
  pick: (model) => set({ model }),
  tick: (layer, on) =>
    set((state) => ({
      overwrite: on
        ? [...state.overwrite.filter((listed) => listed !== layer), layer]
        : state.overwrite.filter((listed) => listed !== layer),
    })),
}))

/** The characters and terms the next Send sends: by default what comes up in the chapter and
 * the pinned ones, else all of them, with the boxes changed by hand on top. */
export function useGlossaryPick(send: ChapterSend) {
  const chapter = `${send.series}/${send.chapter}`
  const stored = useSendState((state) => state.glossary)
  const pick = stored?.chapter === chapter ? stored : { chapter, all: false, changed: {} }
  const goes = (entry: GlossaryEntry) => pick.changed[entry.id] ?? (pick.all || entry.needed)
  const ids = send.glossary.filter(goes).map((entry) => entry.id)
  return {
    all: pick.all,
    goes,
    ids,
    set: (all: boolean) => useSendState.setState({ glossary: { chapter, all, changed: {} } }),
    tick: (id: string, on: boolean) =>
      useSendState.setState({
        glossary: { ...pick, changed: { ...pick.changed, [id]: on } },
      }),
  }
}

/** Remembers that a word the name scan lists isn't a name, for the whole series, and
 * scans again without it. */
export async function notAName(series: string, word: string): Promise<void> {
  await call(commands.addSeriesNotName, series, word)
  await queryClient.invalidateQueries({ queryKey: chapterSendKey })
}

const progressKey = ['cfmt-send-progress'] as const

/** The running Send's calls so far, asked each second while it runs. Free: it asks Koharu. */
export function useSendProgress(running: boolean) {
  return useQuery({
    queryKey: progressKey,
    queryFn: () => commands.getSendProgress(),
    enabled: running,
    refetchInterval: 1000,
  })
}

/** Stops the running Send at once. Its `sendChapter` then ends with the run marked as stopped. */
export async function stopSend(): Promise<void> {
  await call(commands.stopSend)
}

/** Says how a Send ended when its step isn't the open one, where the result shows. */
function sendEnded(type: 'success' | 'error', title: string, description: string): void {
  if (useChapterView.getState().open !== 'send') toast.add({ type, title, description })
}

/** The Send, paid on OpenRouter. The tab shows the estimate and the cap first, and the user presses
 * Send. */
export async function sendChapter(
  chapter: string,
  capUsd: number,
  model: SendModel,
  glossary: string[],
): Promise<void> {
  const state = useSendState.getState()
  if (state.started !== null) return
  useSendState.setState({ started: Date.now(), sentChapter: chapter, done: null, error: null })
  try {
    const done = await commands.sendChapter(capUsd, model, glossary)
    useSendState.setState({
      done,
      run: done.stopped ? state.run : done.run,
      overwrite: [],
      readTo: null,
    })
    if (done.stopped) sendEnded('error', 'Send stopped', `${done.run} ${done.stopped}.`)
    else {
      sendEnded(
        done.error ? 'error' : 'success',
        done.error ? 'Send done, with a failed call' : 'Send done',
        `English for ${done.translated} of ${done.sent} lines. Nothing is in Koharu until Write.${done.error ? ` The last call failed: ${done.error}.` : ''}`,
      )
    }
  } catch (error) {
    useSendState.setState({ error: errorText(error) })
    sendEnded('error', 'Send failed', errorText(error))
  } finally {
    useSendState.setState({ started: null })
    await Promise.all([refresh(chapterSendKey), refresh(spendKey)])
  }
}

/** Writes the run's English into Koharu as one undo step. */
export async function writeRun(run: string, overwrite: EntityId[]) {
  const done = await commands.writeChapterRun(run, overwrite)
  useSendState.setState({ overwrite: [] })
  await refresh(projectKey, pageKey, chapterTagsKey, chapterSendKey)
  return done
}

export async function chooseEnglish(id: string, english: string): Promise<void> {
  await commands.setSeriesEnglish(id, english)
  await refreshGlossary()
}

/** After the series' characters and terms change: what goes out, the estimate, and the tag fields'
 * characters. */
export async function refreshGlossary(): Promise<void> {
  await Promise.all([
    refresh(chapterSendKey, chapterTagsKey),
    queryClient.invalidateQueries({ queryKey: estimateKey }),
  ])
}

export const STAGE1 = 'stage1'

export const runKind = (run: RunSummary) => (run.variant === STAGE1 ? 'Stage 1' : 'Send')

/** A run as the user reads it: "Send · 2026-10-22 13:15". */
export function runLabel(run: RunSummary): string {
  return `${runKind(run)} · ${when(Date.parse(run.created_at))}`
}

export function dollars(value: number | null | undefined, digits = 2): string {
  return value === null || value === undefined ? '—' : `$${value.toFixed(digits)}`
}

const resets: Record<string, string> = {
  daily: ' today',
  weekly: ' this week',
  monthly: ' this month',
}

/** What's left of the OpenRouter key's own limit, in the period it resets by, or that it has none. */
export function keyLimit(key: KeyInfo): string {
  if (key.limit === null) {
    return `OpenRouter key: no limit of its own · ${dollars(key.usage_monthly)} spent this month`
  }
  const period =
    key.limit_reset === null ? '' : (resets[key.limit_reset] ?? ` (resets ${key.limit_reset})`)
  return `OpenRouter key: ${dollars(key.limit_remaining)} left of its ${dollars(key.limit)} limit${period}`
}
