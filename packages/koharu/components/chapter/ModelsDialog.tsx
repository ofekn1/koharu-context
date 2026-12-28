'use client'

import { ChevronDown, ChevronRight } from 'lucide-react'
import { useMemo, useState } from 'react'

import type { ModelSwitch, Source, SourceFailure } from '@koharu/bridge/protocol'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@koharu/ui/components/dialog'
import { Input } from '@koharu/ui/components/input'
import { Spinner } from '@koharu/ui/components/spinner'
import { Switch } from '@koharu/ui/components/switch'

import { remember, remembered } from '../series/api'
import { errorText } from '../series/format'
import { useLocalServer } from './models'
import { HOSTED, type HostedSource, setModelShown, useModelSwitches } from './send'

/** The sources in the order the list shows them. */
const SOURCES: { source: Source; label: string }[] = [
  { source: 'open_router', label: 'OpenRouter' },
  ...Object.entries(HOSTED).map(([source, name]) => ({
    source: source as HostedSource,
    label: `${name}, on your key`,
  })),
  { source: 'lm_studio', label: 'LM Studio, on this PC' },
  { source: 'ollama', label: 'OpenAI-compatible server, on this PC' },
]

/** The OpenAI-compatible provider's label, naming the server that answers there. */
const COMPATIBLE: Record<string, string> = {
  ollama: 'Ollama, on this PC',
  unsloth: 'Unsloth Studio, on this PC',
}

/** The sources folded shut, kept across restarts: OpenRouter's list is long. */
const FOLDED = 'koharu-fork.send.models-folded'

function foldedAtStart(): Set<Source> {
  const kept = remembered(FOLDED)
  return new Set(kept ? (kept.split(',') as Source[]) : [])
}

/** *Choose models*: every model each source has, grouped by source, with a switch for
 * whether Send's picker shows it. Send's preselected OpenRouter models come first and start on;
 * any other OpenRouter model can be turned on, and a model found on this PC or on the user's keys
 * starts on until turned off. Listing them is free: nothing is sent. */
export function ModelsDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  const switches = useModelSwitches(open)
  const compatible = useLocalServer('ollama', open).data
  const [search, setSearch] = useState('')
  const [folded, setFolded] = useState(foldedAtStart)
  const fold = (source: Source) => {
    const next = new Set(folded)
    if (!next.delete(source)) next.add(source)
    remember(FOLDED, next.size ? [...next].join(',') : null)
    setFolded(next)
  }
  const groups = useMemo(() => {
    const words = search.toLowerCase().split(/\s+/).filter(Boolean)
    const found = (entry: ModelSwitch) => {
      const text = `${entry.choice.name} ${entry.choice.model.model}`.toLowerCase()
      return words.every((word) => text.includes(word))
    }
    return SOURCES.map(({ source, label }) => {
      const all = (switches.data?.switches ?? []).filter(
        (entry) => entry.choice.model.source === source,
      )
      return {
        source,
        label: (source === 'ollama' && compatible && COMPATIBLE[compatible]) || label,
        shown: all.filter((entry) => entry.shown).length,
        total: all.length,
        listed: all.filter(found),
        failure: failureText(source, switches.data?.failed ?? []),
      }
    })
  }, [switches.data, search, compatible])

  if (!open) return null
  return (
    <Dialog open onOpenChange={(next) => !next && onClose()}>
      <DialogContent className='grid-cols-1 gap-3 p-5 sm:max-w-lg'>
        <DialogHeader>
          <DialogTitle className='text-[15px]'>Choose models</DialogTitle>
          <DialogDescription className='text-[11px]'>
            Which models Send&apos;s picker shows. Listing them is free: nothing is sent.
          </DialogDescription>
        </DialogHeader>
        <Input
          value={search}
          onChange={(event) => setSearch(event.target.value)}
          placeholder='Search models'
          aria-label='Search models'
          autoComplete='off'
          autoFocus
          className='h-8 text-[12px]'
        />
        {switches.isPending ? (
          <p className='flex items-center gap-2 py-6 text-[12px] text-muted-foreground'>
            <Spinner className='size-3.5' /> Asking each source for its models…
          </p>
        ) : switches.error ? (
          <p className='py-6 text-[12px] text-destructive'>
            The models didn&apos;t load: {errorText(switches.error)}
          </p>
        ) : (
          <div className='-mx-2 max-h-[60vh] overflow-y-auto px-2'>
            {groups.map((group) => {
              // A search shows its matches in a folded source too.
              const open = !folded.has(group.source) || search.trim() !== ''
              return (
                <section key={group.source} aria-label={group.label} className='grid pb-3'>
                  <h3 className='sticky top-0 z-10 bg-popover py-1'>
                    <button
                      type='button'
                      aria-expanded={open}
                      className='flex w-full items-baseline gap-2 rounded-md py-0.5 text-left text-[12px] font-semibold hover:text-foreground/80'
                      onClick={() => fold(group.source)}
                    >
                      {open ? (
                        <ChevronDown className='size-3.5 shrink-0 self-center' />
                      ) : (
                        <ChevronRight className='size-3.5 shrink-0 self-center' />
                      )}
                      {group.label}
                      {group.total > 0 && (
                        <span className='text-[11px] font-normal text-muted-foreground tabular-nums'>
                          {group.shown} of {group.total} shown
                        </span>
                      )}
                    </button>
                  </h3>
                  {open && group.failure && (
                    <p className='text-[11px] wrap-break-word text-destructive'>{group.failure}</p>
                  )}
                  {!open ? null : group.total === 0 ? (
                    !group.failure && (
                      <p className='text-[11px] text-muted-foreground'>{empty(group.source)}</p>
                    )
                  ) : group.listed.length === 0 ? (
                    <p className='text-[11px] text-muted-foreground'>None match.</p>
                  ) : (
                    group.listed.map((entry) => (
                      <div
                        key={entry.choice.model.model}
                        className='flex min-w-0 items-center gap-3 rounded-md px-1.5 py-1 hover:bg-accent'
                      >
                        <span className='grid min-w-0 flex-1'>
                          <span className='truncate text-[12px]'>{entry.choice.name}</span>
                          <span className='truncate text-[10px] text-muted-foreground'>
                            {entry.choice.model.model}
                          </span>
                        </span>
                        <Switch
                          size='sm'
                          checked={entry.shown}
                          aria-label={`Show ${entry.choice.name}`}
                          onCheckedChange={(shown) => void setModelShown(entry.choice.model, shown)}
                        />
                      </div>
                    ))
                  )}
                </section>
              )
            })}
          </div>
        )}
      </DialogContent>
    </Dialog>
  )
}

/** Why a source's list didn't load, for a source with a key: a list that fails isn't a missing
 * key. A server on this PC that doesn't answer is most likely not started, which its empty line
 * already says, so its failure stays in the log. */
function failureText(source: Source, failed: SourceFailure[]): string | undefined {
  if (source === 'lm_studio' || source === 'ollama') return undefined
  const failure = failed.find((entry) => entry.source === source)
  if (!failure) return undefined
  const name = source === 'open_router' ? 'OpenRouter' : HOSTED[source]
  return `${name}'s model list didn't load: ${failure.error}`
}

function empty(source: Source): string {
  switch (source) {
    case 'open_router':
      return "Add OpenRouter's key in Settings, Providers, to choose from its models."
    case 'lm_studio':
    case 'ollama':
      return 'None: start the server, then open this again.'
    default:
      return `Add a ${HOSTED[source]} key in Settings, Providers, to choose from its models.`
  }
}
