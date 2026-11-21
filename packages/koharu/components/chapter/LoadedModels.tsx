'use client'

import { MemoryStick } from 'lucide-react'
import { useState } from 'react'

import type { SendModel, TranslateHost } from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import { Spinner } from '@koharu/ui/components/spinner'
import { cn } from '@koharu/ui/lib/utils'

import { errorText } from '../series/format'
import {
  loadLocal,
  loadTranslate,
  unloadLocal,
  unloadTranslate,
  useLocalModel,
  useTranslateModel,
} from './models'

const tokens = (count: number) => `${count.toLocaleString()} tokens`

const HOSTS: Record<TranslateHost, string> = {
  koharu: 'in Koharu',
  lm_studio: 'in LM Studio',
  ollama: 'in Ollama',
  online: 'online',
}

/** Load and Unload for the translate model picked beside Run, wherever it runs. Unload also
 * frees Koharu's Detection, OCR and Inpainting models and the agent's second OCR engine, so the GPU
 * is free for a Send on this PC. Hidden for a hosted provider while no second engine is loaded. */
export function TranslateLoad({ running }: { running: boolean }) {
  const state = useTranslateModel()
  const [busy, setBusy] = useState(false)
  const data = state.data
  const second = data?.second_engine ?? null
  if (data?.host === 'online' && second === null) return null
  // Unload while either is loaded: an agent's engine counts, since nothing else frees it.
  const loaded = (data?.loaded ?? false) || second !== null
  const run = (action: () => Promise<unknown>) => {
    setBusy(true)
    void action()
      .catch(() => undefined)
      .finally(() => setBusy(false))
  }
  const engine = second !== null ? ` The agent's second OCR engine (${second}) is loaded too.` : ''
  const title = state.error
    ? `Couldn't tell whether it's loaded: ${errorText(state.error)}`
    : data
      ? data.loaded
        ? `Loaded ${HOSTS[data.host]}${data.context_length !== null ? `, ${tokens(data.context_length)} of context` : ''}.${engine} Unload also frees Koharu's Detection, OCR and Inpainting models.`
        : loaded
          ? `Not loaded ${HOSTS[data.host]}.${engine} Unload frees it, with Koharu's Detection, OCR and Inpainting models.`
          : `Not loaded ${HOSTS[data.host]}. Run loads it by itself; Load does it now.`
      : undefined
  return (
    <Button
      type='button'
      size='sm'
      variant='ghost'
      title={title}
      className={cn(
        'h-7 gap-1 rounded-lg bg-foreground/[0.05] px-2 text-[10px] font-normal text-muted-foreground hover:bg-primary/10 hover:text-foreground',
        loaded && 'text-foreground',
      )}
      disabled={busy || running || !data}
      onClick={() => run(loaded ? unloadTranslate : loadTranslate)}
    >
      {busy ? (
        <Spinner className='size-3' />
      ) : (
        <MemoryStick className={cn('size-3', loaded && 'text-primary')} />
      )}
      {busy ? (loaded ? 'Unloading…' : 'Loading…') : loaded ? 'Unload' : 'Load'}
    </Button>
  )
}

/** Load and Unload for the model picked for Send on this PC, with the context the chapter
 * needs. `context` is that context, from the estimate; null until it's in. */
export function SendModelLoad({ model, context }: { model: SendModel; context: number | null }) {
  const state = useLocalModel(model)
  const [busy, setBusy] = useState<string | null>(null)
  const [failed, setFailed] = useState<string | null>(null)
  const run = async (label: string, action: () => Promise<unknown>) => {
    setBusy(label)
    setFailed(null)
    try {
      await action()
    } catch (error) {
      setFailed(errorText(error))
    } finally {
      setBusy(null)
    }
  }
  const loaded = state.data?.loaded
  const loadedContext = state.data?.context_length ?? null
  const short =
    loaded && context !== null && loadedContext !== null && loadedContext < context
      ? { have: loadedContext, need: context }
      : null
  const ollama = model.source === 'ollama'
  const action = (label: string, disabled: boolean, act: () => Promise<unknown>) => (
    <Button
      variant='outline'
      size='sm'
      className='h-7 px-2 text-[12px]'
      disabled={disabled || busy !== null}
      onClick={() => void run(label, act)}
    >
      {busy === label && <Spinner className='size-3' />}
      {label}
    </Button>
  )

  return (
    <div className='grid gap-1.5 rounded-lg border border-border/80 bg-background px-3 py-2 text-[12px] leading-[17px]'>
      <div className='grid grid-cols-[minmax(0,1fr)_auto] items-center gap-1.5'>
        <span className='min-w-0 truncate'>
          {model.model}{' '}
          <span className='text-muted-foreground'>
            {state.error
              ? `unknown: ${errorText(state.error)}`
              : state.data === undefined
                ? 'asking…'
                : loaded
                  ? `loaded${loadedContext !== null ? `, ${tokens(loadedContext)} of context` : ''}`
                  : 'not loaded'}
          </span>
        </span>
        <span className='flex shrink-0 gap-1'>
          {ollama
            ? action('Load', loaded !== false, () => loadLocal(model, 0))
            : action(
                context !== null ? `Load at ${tokens(context)}` : 'Load',
                context === null || (loaded === true && !short),
                () => loadLocal(model, context ?? 0),
              )}
          {action('Unload', !loaded, () => unloadLocal(model))}
        </span>
      </div>
      {short && (
        <span className='text-amber-800 dark:text-amber-200'>
          {ollama
            ? `Ollama loads it with ${tokens(short.have)}, short of this chapter's ${tokens(short.need)}. Set OLLAMA_CONTEXT_LENGTH and start Ollama again.`
            : `Loaded with ${tokens(short.have)}, short of this chapter's ${tokens(short.need)}: load it again.`}
        </span>
      )}
      {failed && <span className='text-destructive'>{failed}</span>}
    </div>
  )
}
