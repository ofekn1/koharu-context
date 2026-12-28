'use client'

import { useState, type ReactNode } from 'react'

import type { ChapterSend, LocalKind, SendModel } from '@koharu/bridge/protocol'
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectLabel,
  SelectSeparator,
  SelectTrigger,
  SelectValue,
} from '@koharu/ui/components/select'

import { errorText } from '../series/format'
import { SERVERS, useLocalModel, useLocalServer } from './models'
import { ModelsDialog } from './ModelsDialog'
import {
  EFFORTS,
  effortName,
  HOSTED,
  type HostedSource,
  isLocal,
  OFF,
  setDefaultModel,
  useDefaultSendModel,
  useSendModels,
  useTurnsOff,
} from './send'

const CHOOSE = 'choose'
const SET_DEFAULT = 'set-default'
const NO_MODEL = 'no-model'
const DEFAULT_EFFORT = 'default'

export const pickKey = (model: SendModel) => `${model.source}|${model.model}`

/** The model a Send or an Ask calls: the one picked this session, then the default, each while
 * the picker still lists it or it's on this PC; else Send's own, unless the picker doesn't list
 * it (no OpenRouter key, or hidden in *Choose models*): then the first it does. A local server
 * that stops answering drops its models from the list, and the call should say so rather than
 * move to a paid model. */
export function useCallModel(send: ChapterSend, picked: SendModel | null): SendModel {
  const choices = useSendModels().data
  const saved = useDefaultSendModel().data ?? null
  const lists = (model: SendModel) =>
    choices?.some((choice) => pickKey(choice.model) === pickKey(model)) ?? true
  const usable = (model: SendModel | null) =>
    model && (lists(model) || isLocal(model)) ? model : null
  return (
    usable(picked) ??
    usable(saved) ??
    (lists(send.model) ? send.model : (choices?.[0]?.model ?? send.model))
  )
}

/** Whether `a` and `b` are the same model at the same effort. */
const sameCall = (a: SendModel, b: SendModel | null) =>
  b !== null && pickKey(a) === pickKey(b) && (a.effort ?? null) === (b.effort ?? null)

/** Where `model` runs, as the line under the picker says it: on this PC, through the server that
 * answers there, `server`, while it isn't known yet the provider's. */
export function whereItRuns(model: SendModel, server?: LocalKind): string {
  switch (model.source) {
    case 'open_router':
      return 'on OpenRouter'
    case 'lm_studio':
      return 'on this PC, through LM Studio'
    case 'ollama':
      return `on this PC, through ${SERVERS[server ?? 'open_ai_compatible']}`
    default:
      return `on your ${HOSTED[model.source]} key`
  }
}

/** The model a call goes to, for Send and Ask alike: Send's own and the others that
 * passed the harness's bar on OpenRouter, a model a server on this PC has, or one a hosted API lists on
 * the user's key, as *Choose models* shows or hides them, which also turns on any other
 * OpenRouter model. Picking one sets its effort, which can then be changed. *Set as default*
 * saves the model at its effort as the one both pickers start on, and the list marks it. Under
 * it, where the model runs, then `detail`. */
export function ModelPicker({
  model,
  onPick,
  detail,
}: {
  model: SendModel
  onPick: (model: SendModel) => void
  detail?: ReactNode
}) {
  const models = useSendModels()
  const saved = useDefaultSendModel().data ?? null
  const server = useLocalServer(model.source)
  // Unsloth Studio says whether reasoning turns off only for a loaded model, so it's asked again
  // once the model loads.
  const local = useLocalModel(model)
  const turnsOff = useTurnsOff(model, local.data?.loaded)
  const choices = models.data ?? []
  const [choosing, setChoosing] = useState(false)
  const listed = choices.find((choice) => pickKey(choice.model) === pickKey(model))
  const cloud = choices.filter((choice) => choice.model.source === 'open_router')
  const onPc = choices.filter((choice) => isLocal(choice.model))
  const keys = Object.entries(HOSTED).map(([source, name]) => ({
    name,
    models: choices.filter((choice) => choice.model.source === (source as HostedSource)),
  }))
  const value = listed ? pickKey(model) : NO_MODEL
  const item = (choice: (typeof choices)[number]) => (
    <SelectItem key={pickKey(choice.model)} value={pickKey(choice.model)}>
      <span className='min-w-0 flex-1 py-0.5 text-[12px] leading-4 whitespace-normal'>
        {choice.name}
        {saved && pickKey(saved) === pickKey(choice.model) && (
          <span className='text-muted-foreground'> · default</span>
        )}
      </span>
    </SelectItem>
  )

  return (
    <div className='grid gap-1.5 text-[13px]'>
      <div className='flex flex-wrap gap-2'>
        <Select
          value={value}
          onValueChange={(picked) => {
            if (picked === CHOOSE) {
              setChoosing(true)
              return
            }
            if (picked === SET_DEFAULT) {
              void setDefaultModel(model)
              return
            }
            const choice = choices.find((listed) => pickKey(listed.model) === picked)
            if (choice) onPick(choice.model)
          }}
        >
          <SelectTrigger aria-label='Model' className='h-8.5 min-w-0 flex-[2_1_8.5rem] text-[13px]'>
            <SelectValue>
              {value === NO_MODEL
                ? models.isPending
                  ? 'Asking for models…'
                  : isLocal(model)
                    ? `${model.model}: ${model.source === 'lm_studio' ? 'LM Studio' : SERVERS.open_ai_compatible} doesn't answer. Is it running?`
                    : 'No model: add a key in Settings, Providers, or choose models'
                : (listed?.name ?? model.model)}
            </SelectValue>
          </SelectTrigger>
          <SelectContent className='w-72 max-w-[calc(100vw-1rem)]'>
            {cloud.length > 0 && (
              <SelectGroup>
                <SelectLabel>OpenRouter</SelectLabel>
                {cloud.map(item)}
              </SelectGroup>
            )}
            <SelectGroup>
              <SelectLabel>On this PC</SelectLabel>
              {onPc.map(item)}
              {!onPc.length && (
                <SelectItem value='none' disabled>
                  {models.isPending
                    ? 'Asking the servers on this PC…'
                    : 'None shown: start LM Studio, Ollama or Unsloth Studio, or choose models'}
                </SelectItem>
              )}
            </SelectGroup>
            {keys
              .filter((key) => key.models.length > 0)
              .map((key) => (
                <SelectGroup key={key.name}>
                  <SelectLabel>{key.name}, on your key</SelectLabel>
                  {key.models.map(item)}
                </SelectGroup>
              ))}
            <SelectSeparator />
            {listed && !sameCall(model, saved) && (
              <SelectItem value={SET_DEFAULT}>Set as default</SelectItem>
            )}
            <SelectItem value={CHOOSE}>Choose models…</SelectItem>
          </SelectContent>
        </Select>
        <Select
          value={model.effort ?? DEFAULT_EFFORT}
          onValueChange={(effort) =>
            effort && onPick({ ...model, effort: effort === DEFAULT_EFFORT ? null : effort })
          }
        >
          <SelectTrigger
            aria-label='Reasoning effort'
            className='h-8.5 min-w-0 flex-[1_1_5rem] text-[13px]'
          >
            <SelectValue>{model.effort ? effortName(model.effort) : 'Default'}</SelectValue>
          </SelectTrigger>
          <SelectContent>
            <SelectItem value={DEFAULT_EFFORT}>default effort</SelectItem>
            {EFFORTS.filter((effort) => effort !== OFF || turnsOff.data).map((effort) => (
              <SelectItem key={effort} value={effort}>
                {effortName(effort)}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
      {listed && (
        <span className='text-[12px] leading-[17px] text-muted-foreground'>
          {whereItRuns(model, server.data)}
          {detail}
        </span>
      )}
      <ModelsDialog open={choosing} onClose={() => setChoosing(false)} />
      {models.error && (
        <span className='text-[12px] leading-[17px] text-destructive'>
          The local models didn&apos;t load: {errorText(models.error)}
        </span>
      )}
    </div>
  )
}
