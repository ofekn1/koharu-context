'use client'

import { useState, type ReactNode } from 'react'

import type { ChapterSend, SendModel } from '@koharu/bridge/protocol'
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
import { ModelsDialog } from './ModelsDialog'
import {
  EFFORTS,
  effortName,
  HOSTED,
  type HostedSource,
  isLocal,
  OFF,
  useSendModels,
  useTurnsOff,
} from './send'

const CHOOSE = 'choose'
const NO_MODEL = 'no-model'
const DEFAULT_EFFORT = 'default'

export const pickKey = (model: SendModel) => `${model.source}|${model.model}`

/** The model a Send or an Ask calls: the one picked, while the picker still lists it or it's on
 * this PC; else Send's own, unless the picker doesn't list it (no OpenRouter key, or hidden in
 * *Choose models*): then the first it does. A local server that stops answering drops its models
 * from the list, and the call should say so rather than move to a paid model. */
export function useCallModel(send: ChapterSend, picked: SendModel | null): SendModel {
  const choices = useSendModels().data
  const lists = (model: SendModel) =>
    choices?.some((choice) => pickKey(choice.model) === pickKey(model)) ?? true
  return (
    (picked && (lists(picked) || isLocal(picked)) ? picked : null) ??
    (lists(send.model) ? send.model : (choices?.[0]?.model ?? send.model))
  )
}

/** Where `model` runs, as the line under the picker says it. */
export function whereItRuns(model: SendModel): string {
  switch (model.source) {
    case 'open_router':
      return 'on OpenRouter'
    case 'lm_studio':
      return 'on this PC, through LM Studio'
    case 'ollama':
      return 'on this PC, through Ollama'
    default:
      return `on your ${HOSTED[model.source]} key`
  }
}

/** The model a call goes to, for Send and Ask alike: Send's own and the others that
 * passed the harness's bar on OpenRouter, a model LM Studio or Ollama has on this PC, or one a hosted API lists on
 * the user's key, as *Choose models* shows or hides them, which also turns on any other
 * OpenRouter model. Picking one sets its effort, which can then be changed. Under it, where the
 * model runs, then `detail`. */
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
  const turnsOff = useTurnsOff(model)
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
            const choice = choices.find((listed) => pickKey(listed.model) === picked)
            if (choice) onPick(choice.model)
          }}
        >
          <SelectTrigger aria-label='Model' className='h-8.5 min-w-0 flex-[2_1_10rem] text-[13px]'>
            <SelectValue>
              {value === NO_MODEL
                ? models.isPending
                  ? 'Asking for models…'
                  : isLocal(model)
                    ? `${model.model}: ${model.source === 'lm_studio' ? 'LM Studio' : 'Ollama'} doesn't answer. Is it running?`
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
                    ? 'Asking LM Studio and Ollama…'
                    : 'None shown: start LM Studio or Ollama, or choose models'}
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
            className='h-8.5 min-w-0 flex-[1_1_6rem] text-[13px]'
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
          {whereItRuns(model)}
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
