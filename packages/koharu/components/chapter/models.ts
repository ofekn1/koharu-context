'use client'

import { useQuery } from '@tanstack/react-query'

import { call } from '@/lib/backend'
import { queryClient } from '@/lib/queries'
import { useKoharuStore } from '@/lib/store'
import { modelKey } from '@/lib/translation'
import {
  commands,
  type Estimate,
  type LocalModel,
  type SendModel,
  type TranslateModel,
} from '@koharu/bridge/protocol'

import { isLocal } from './send'

const translateKey = ['cfmt-translate-model'] as const
const localKey = ['cfmt-local-model'] as const

// Asked again every few seconds while shown: Run loads the translate model by itself, and LM Studio
// and Ollama load and unload theirs on their own too. Free and on this PC.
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

const localModelKey = (model: SendModel) => [...localKey, model.source, model.model]

/** Whether the model picked for Send on this PC is loaded in LM Studio or Ollama, and its
 * context. */
export function useLocalModel(model: SendModel) {
  return useQuery({
    queryKey: localModelKey(model),
    queryFn: () => commands.getLocalModel(model),
    enabled: isLocal(model) && Boolean(model.model.trim()),
    refetchInterval: POLL,
    retry: false,
  })
}

const setLocal = (model: SendModel, state: LocalModel) =>
  queryClient.setQueryData(localModelKey(model), state)

/** In LM Studio with `context` tokens; in Ollama with its own default, which a Send keeps. */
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

/** Whether a Send would find the model short: LM Studio would load it at its own default context
 * just in time, so it's loaded at the chapter's first. Ollama loads it at its default either way. */
export const needsLoad = (model: SendModel, state: LocalModel | undefined, context: number) =>
  model.source === 'lm_studio' &&
  state !== undefined &&
  (!state.loaded || (state.context_length ?? 0) < context)
