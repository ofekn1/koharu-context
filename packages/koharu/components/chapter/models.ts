'use client'

import { useQuery } from '@tanstack/react-query'

import { call } from '@/lib/backend'
import { queryClient } from '@/lib/queries'
import { useKoharuStore } from '@/lib/store'
import { modelKey } from '@/lib/translation'
import {
  commands,
  type Estimate,
  type LocalKind,
  type LocalModel,
  type SendModel,
  type Source,
  type TranslateModel,
} from '@koharu/bridge/protocol'

import { isLocal } from './send'

const translateKey = ['cfmt-translate-model'] as const
const localKey = ['cfmt-local-model'] as const
const serverKey = ['cfmt-local-server'] as const

// Asked again every few seconds while shown: Run loads the translate model by itself, and the
// servers on this PC load and unload theirs on their own too. Free and on this PC.
const POLL = 5_000

/** The translate model beside Run: where it runs and whether it's loaded. Asked again when
 * another is picked. */
export function useTranslateModel() {
  const model = useKoharuStore((state) => state.preferences?.pipeline.translation.model)
  return useQuery({
    queryKey: [...translateKey, model ? `${modelKey(model)}|${model.quantization ?? ''}` : null],
    queryFn: () => commands.getTranslateModel(),
    enabled: Boolean(model),
    refetchInterval: POLL,
    retry: false,
  })
}

// Errors show as Run's do, app-wide.
const setTranslate = (command: () => Promise<TranslateModel>) =>
  call(command).then(() => queryClient.invalidateQueries({ queryKey: translateKey }))

export const loadTranslate = () => setTranslate(commands.loadTranslateModel)

/** Also frees Koharu's Detection, OCR and Inpainting models. */
export const unloadTranslate = () => setTranslate(commands.unloadTranslateModel)

/** The servers' names in a sentence. */
export const SERVERS: Record<LocalKind, string> = {
  lm_studio: 'LM Studio',
  ollama: 'Ollama',
  unsloth: 'Unsloth Studio',
  open_ai_compatible: 'the OpenAI-compatible server',
}

/** Which server answers for a source on this PC: behind the OpenAI-compatible provider it may be
 * Ollama, Unsloth Studio or another, and the user can start another at any time. */
export function useLocalServer(source: Source, on = true) {
  const local = source === 'lm_studio' || source === 'ollama'
  return useQuery({
    queryKey: [...serverKey, source],
    queryFn: () => commands.getLocalServer(source),
    enabled: local && on,
    refetchInterval: POLL,
    retry: false,
  })
}

/** Whether the server can say what it has loaded, and load and unload. */
export const manages = (kind: LocalKind | undefined) =>
  kind !== undefined && kind !== 'open_ai_compatible'

const localModelKey = (model: SendModel) => [...localKey, model.source, model.model]

/** Whether the model picked for Send on this PC is loaded on its server, and its context. Not
 * asked of a server that doesn't say. */
export function useLocalModel(model: SendModel) {
  const server = useLocalServer(model.source)
  return useQuery({
    queryKey: localModelKey(model),
    queryFn: () => commands.getLocalModel(model),
    enabled: isLocal(model) && Boolean(model.model.trim()) && manages(server.data),
    refetchInterval: POLL,
    retry: false,
  })
}

const setLocal = (model: SendModel, state: LocalModel) =>
  queryClient.setQueryData(localModelKey(model), state)

/** In LM Studio with `context` tokens; in Ollama with its own default, which a Send keeps, and in
 * Unsloth Studio with the settings saved for it there. */
export async function loadLocal(model: SendModel, context: number): Promise<LocalModel> {
  const state = await commands.loadLocalModel(model, context)
  setLocal(model, state)
  return state
}

export async function unloadLocal(model: SendModel): Promise<void> {
  setLocal(model, await commands.unloadLocalModel(model))
}

/** The context a chapter needs on this PC: what the estimate says it reads and writes, rounded up to
 * a multiple of 1,024, so a small change to what goes out doesn't load the model again. */
export const contextFor = (estimate: Estimate) =>
  Math.ceil((estimate.input_tokens + estimate.output_tokens) / 1024) * 1024

/** Whether a Send would find the model short or not there: LM Studio would load it at its own
 * default context just in time, so it's loaded at the chapter's first, and Unsloth Studio doesn't
 * load it for a call unless set to. Ollama loads it at its default either way. */
export function needsLoad(
  kind: LocalKind | undefined,
  state: LocalModel | undefined,
  context: number,
) {
  if (state === undefined) return false
  if (kind === 'unsloth') return !state.loaded
  return kind === 'lm_studio' && (!state.loaded || (state.context_length ?? 0) < context)
}

/** " at 32,768 tokens" for a load that takes `context`; nothing for a server that loads a model
 * with its own. */
export const atContext = (kind: LocalKind | undefined, context: number | null) =>
  kind === 'lm_studio' && context !== null ? ` at ${context.toLocaleString()} tokens` : ''
