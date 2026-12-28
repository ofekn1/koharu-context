'use client'

import { ChevronRight, Send, Square, TriangleAlert } from 'lucide-react'
import { useEffect, useState, type ReactNode } from 'react'

import { useKoharuStore } from '@/lib/store'
import type { ChapterSend, Estimate, GlossaryEntry } from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import { Checkbox } from '@koharu/ui/components/checkbox'
import { Input } from '@koharu/ui/components/input'
import { Spinner } from '@koharu/ui/components/spinner'
import { cn } from '@koharu/ui/lib/utils'

import { setFeature, useFeature } from '../preferences/features'
import type { Adding } from '../series/CastEditor'
import { errorText } from '../series/format'
import { useChapterView } from './api'
import { SendModelLoad } from './LoadedModels'
import { ModelPicker, useCallModel } from './ModelPicker'
import {
  atContext,
  contextFor,
  loadLocal,
  needsLoad,
  useLocalModel,
  useLocalServer,
} from './models'
import { PageLinks } from './RunsPanel'
import {
  chooseEnglish,
  dollars,
  hostedName,
  isLocal,
  keyLimit,
  sendChapter,
  stopSend,
  useGlossaryPick,
  useOpenRouterSpend,
  useSendEstimate,
  useSendModels,
  useSendProgress,
  useSendState,
  notAName,
} from './send'
import { whosWho } from './TagFields'

/** Send: the model, what goes out, the names Send would guess, the estimate, the
 * month's spend and this Send's cap, then the call: paid on OpenRouter or a provider's key, free on
 * this PC. The lists start closed, so the estimate and the button are on the first screen, and a
 * warning whose fix is elsewhere has a button that goes there. `onAdd` opens Characters & Terms with a word to add. */
export function SendPanel({
  send,
  onAdd,
}: {
  send: ChapterSend
  onAdd?: (adding: Adding) => void
}) {
  const { started, pick } = useSendState()
  // The last Send's result, shown only on the chapter it was of.
  const chapter = `${send.series}/${send.chapter}`
  const done = useSendState((state) => (state.sentChapter === chapter ? state.done : null))
  const error = useSendState((state) => (state.sentChapter === chapter ? state.error : null))
  const setOpen = useChapterView((state) => state.setOpen)
  const setFilter = useChapterView((state) => state.setFilter)
  const openSettings = useKoharuStore((state) => state.setSettingsOpen)
  const choices = useSendModels().data
  const model = useCallModel(
    send,
    useSendState((state) => state.model),
  )
  const noModel = choices !== undefined && choices.length === 0
  const local = isLocal(model)
  const hosted = hostedName(model)
  const glossary = useGlossaryPick(send)
  const whosWhoOn = useFeature(whosWho)
  const estimate = useSendEstimate(send.sent, model, glossary.ids, whosWhoOn)
  const missing = send.glossary.filter((entry) => !entry.english && entry.lines > 0)
  const spend = useOpenRouterSpend(model.source === 'open_router')
  const [cap, setCap] = useState(() => send.default_cap_usd.toFixed(2))
  const capUsd = Number(cap)
  const cost = estimate.data?.cost_usd
  // A hosted model OpenRouter can't price: it still sends, without an estimate or a cap.
  const unpriced = estimate.data?.unpriced ?? null
  const overCap = cost !== undefined && cost > capUsd
  const ready = Boolean(estimate.data) && capUsd > 0 && !overCap && started === null && !noModel
  const context = estimate.data ? contextFor(estimate.data) : null
  const localState = useLocalModel(model).data
  const server = useLocalServer(model.source).data
  const loadFirst = context !== null && needsLoad(server, localState, context)
  const [loading, setLoading] = useState<string | null>(null)
  const loadAndSend = async () => {
    setLoading(loadFirst ? '' : null)
    if (loadFirst) {
      try {
        await loadLocal(model, context)
      } catch (error) {
        setLoading(errorText(error))
        return
      }
      setLoading(null)
    }
    await sendChapter(chapter, capUsd, model, glossary.ids)
  }

  return (
    <>
      <div className='grid gap-1.5'>
        <ModelPicker
          model={model}
          onPick={(next) => {
            // A failed load was of the model picked before.
            setLoading(null)
            pick(next)
          }}
        />
        {noModel && (
          <Button
            variant='outline'
            size='sm'
            className='h-8 justify-self-start text-[12px]'
            onClick={() => openSettings(true)}
          >
            Open Settings
          </Button>
        )}
        <p
          className='text-[12px] leading-[17px] text-muted-foreground'
          title='The rest are not_text, have Translate off or have no Japanese.'
        >
          {send.sent} of {send.blocks} lines go out, in one call, with every line&apos;s{' '}
          {whosWhoOn ? 'tags' : 'type'}
          {send.series_text ? ", and the series' summary, translation notes and style rules" : ''}.
        </p>
      </div>

      {send.no_japanese.length > 0 && (
        <Warning>
          <span title="OCR read nothing for them, or didn't run on their page: the editor's Process menu runs it.">
            {send.no_japanese.length} line{send.no_japanese.length === 1 ? ' has' : 's have'} no
            Japanese, so Send leaves {send.no_japanese.length === 1 ? 'it' : 'them'} out. Run OCR
            first: <PageLinks lines={send.no_japanese} />
          </span>
        </Warning>
      )}
      {send.glossary.length > 0 && <GlossaryPick entries={send.glossary} pick={glossary} />}
      {missing.length > 0 && <MissingNames names={missing} />}
      <UnlistedNames send={send} onAdd={onAdd} />
      {send.reviewed < send.blocks && (
        <Warning
          action={
            <WarningAction
              title="Review's Unreviewed filter"
              onClick={() => {
                setFilter('unreviewed')
                setOpen('review')
              }}
            >
              Show them
            </WarningAction>
          }
        >
          <span title="Send tells the model each line's tags were checked.">
            {send.blocks - send.reviewed} of {send.blocks} lines not reviewed
          </span>
        </Warning>
      )}
      {!whosWhoOn && send.whos_who > 0 && (
        <Warning
          action={
            <WarningAction
              title="Turns Who's who tags on, as its switch in Settings, Features does"
              // A failure is `call`'s toast, and the warning stays.
              onClick={() => void setFeature(whosWho, true).catch(() => undefined)}
            >
              Send them
            </WarningAction>
          }
        >
          <span title='Spoken by, spoken to and talked about. They stay on the lines either way; a model smaller than Sonnet translates better with them.'>
            Who&apos;s who is off: {send.whos_who} line{send.whos_who === 1 ? "'s" : "s'"} tags
            aren&apos;t sent
          </span>
        </Warning>
      )}
      {unpriced && <Warning>{unpriced}</Warning>}

      <div className='grid gap-2.5 rounded-lg bg-foreground/[0.04] p-3 text-[12px] leading-[17px]'>
        {estimate.isPending && estimate.fetchStatus !== 'idle' ? (
          <span className='text-muted-foreground'>Estimating (free: no model is called)…</span>
        ) : estimate.error ? (
          <span className='text-destructive'>Couldn't estimate: {errorText(estimate.error)}</span>
        ) : local && estimate.data ? (
          <>
            <div className='flex items-baseline justify-between gap-2'>
              <span className='text-[13px]'>On this PC</span>
              <span className='text-[20px] leading-none font-semibold'>Free</span>
            </div>
            <span className='text-muted-foreground'>
              About {estimate.data.input_tokens.toLocaleString()} input tokens. Nothing goes online.
              The model must be loaded with a context of at least{' '}
              {contextFor(estimate.data).toLocaleString()} tokens, more if it thinks.
            </span>
            <Corrected estimate={estimate.data} />
          </>
        ) : estimate.data ? (
          <div className='grid gap-1' title='With room for reasoning, before retries'>
            <div className='flex items-baseline justify-between gap-2'>
              <span className='text-[13px]'>Estimate</span>
              <span className='text-[20px] leading-none font-semibold tabular-nums'>
                {unpriced ? 'Unknown' : dollars(estimate.data.cost_usd)}
              </span>
            </div>
            <span className='text-muted-foreground tabular-nums'>
              {estimate.data.calls} call · {estimate.data.input_tokens.toLocaleString()} in ·{' '}
              {estimate.data.output_tokens.toLocaleString()} out
            </span>
            {hosted && !unpriced && (
              <span className='text-muted-foreground'>
                At {hosted}&apos;s list price: nothing if the key is on a free tier, which Koharu
                can&apos;t tell.
              </span>
            )}
            <Corrected estimate={estimate.data} />
          </div>
        ) : null}

        {!local && (
          <>
            <label className='flex flex-wrap items-center gap-2 text-[13px]'>
              <span className='shrink-0'>Stop at $</span>
              <Input
                type='number'
                min='0.01'
                step='0.25'
                value={cap}
                aria-label='Cap for this Send, in dollars'
                onChange={(event) => setCap(event.target.value)}
                className='h-7.5 w-20 bg-background px-2 text-[13px] tabular-nums'
              />
              <span className='text-[12px] text-muted-foreground'>for this Send</span>
            </label>
            <span className={overCap ? 'text-destructive' : 'text-muted-foreground'}>
              {overCap
                ? 'The estimate is over this cap, so Send is refused.'
                : unpriced
                  ? "Doesn't hold this Send: its cost isn't known."
                  : 'Refused if the estimate is over it; stops before any call that would cross it.'}
            </span>
            {/* A hosted API shows a key's spend only in its console: no line for a Send there. */}
            {!hosted && (
              <span
                className='text-muted-foreground'
                title="The key's own limit, set at OpenRouter. The account's credit still applies: Koharu can't see it with an ordinary key."
              >
                {spend.data
                  ? keyLimit(spend.data)
                  : spend.error
                    ? `The key's limit didn't load: ${errorText(spend.error)}`
                    : "Loading the key's limit…"}
              </span>
            )}
          </>
        )}

        {local && <SendModelLoad model={model} context={context} />}
      </div>

      <Button
        className='h-auto min-h-10 py-2 text-[13px] font-semibold whitespace-normal'
        disabled={!ready || loading === ''}
        onClick={() => void loadAndSend()}
      >
        {loading === '' ? (
          <>
            <Spinner className='size-3.5' /> Loading {model.model}
            {atContext(server, context)}…
          </>
        ) : started !== null ? (
          <>
            <Spinner className='size-3.5' /> Sending, started{' '}
            {new Date(started).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}…
          </>
        ) : overCap ? (
          'The estimate is over the cap'
        ) : local && loadFirst ? (
          <>
            <Send className='size-3.5' /> Load{atContext(server, context)}, then send on this PC
            (free)
          </>
        ) : local ? (
          <>
            <Send className='size-3.5' /> Send on this PC (free)
          </>
        ) : hosted && unpriced ? (
          <>
            <Send className='size-3.5' /> Send on your {hosted} key (cost unknown, no cap)
          </>
        ) : hosted ? (
          <>
            <Send className='size-3.5' /> Send on your {hosted} key for about {dollars(cost)} (stops
            at {dollars(capUsd || 0)})
          </>
        ) : (
          <>
            <Send className='size-3.5' /> Send for about {dollars(cost)} (stops at{' '}
            {dollars(capUsd || 0)})
          </>
        )}
      </Button>

      {started !== null && <Running started={started} />}
      {loading && (
        <p className='text-[12px] leading-5 text-destructive'>Couldn't load it: {loading}</p>
      )}
      {error && <p className='text-[12px] leading-5 text-destructive'>{error}</p>}
      {done && (
        <p className='text-[12px] leading-5'>
          {done.stopped ? (
            <span className='text-destructive'>
              {done.run} {done.stopped}.
            </span>
          ) : (
            <>
              Done: {done.run}, {done.calls} call{done.calls === 1 ? '' : 's'},{' '}
              {dollars(done.cost_usd, 4)}, English for {done.translated} of {done.sent} lines, with{' '}
              {done.glossary} characters and terms. Nothing is in Koharu yet:{' '}
              <button
                type='button'
                className='font-medium text-primary underline underline-offset-2'
                onClick={() => setOpen('write')}
              >
                write it
              </button>
              .
              {done.error && (
                <span className='text-destructive'> The last call failed: {done.error}.</span>
              )}
            </>
          )}
          {done.stage1 && (
            <span className='text-muted-foreground'>
              {' '}
              Stage 1's text was kept first, as {done.stage1}.
            </span>
          )}
        </p>
      )}
    </>
  )
}

/** How the input count was corrected by the series' past runs on the model, when it has any. */
function Corrected({ estimate }: { estimate: Estimate }) {
  const correction = estimate.correction
  if (!correction) return null
  const percent = Math.round(Math.abs(correction.factor - 1) * 100)
  const runs = correction.runs === 1 ? 'last run' : `last ${correction.runs} runs`
  return (
    <span className='text-muted-foreground'>
      Input {correction.factor >= 1 ? 'raised' : 'lowered'} {percent}%, by how far off the count was
      on this series' {runs} on this model.
    </span>
  )
}

/** How many of the warnings below wait in Send, for its row while it's closed. */
export const sendWarnings = (send: ChapterSend, whosWhoOn: boolean) =>
  [
    send.no_japanese.length > 0,
    send.glossary.some((entry) => !entry.english && entry.lines > 0),
    send.unlisted.length > 0,
    send.reviewed < send.blocks,
    !whosWhoOn && send.whos_who > 0,
  ].filter(Boolean).length

/** A warning, with the button that goes to its fix when the fix is somewhere else. */
function Warning({ children, action }: { children: ReactNode; action?: ReactNode }) {
  return (
    <div className='flex items-start gap-1.5 rounded-lg bg-amber-500/10 px-3 py-2 text-[12px] leading-[17px] text-amber-900 dark:text-amber-200'>
      <TriangleAlert className='mt-0.5 size-3.5 shrink-0' />
      <div className='grid min-w-0 flex-1 gap-2'>{children}</div>
      {action}
    </div>
  )
}

function WarningAction({
  title,
  onClick,
  children,
}: {
  title: string
  onClick: () => void
  children: ReactNode
}) {
  return (
    <Button
      variant='outline'
      size='sm'
      className='-my-0.5 h-6 shrink-0 border-amber-500/40 bg-transparent px-2 text-[11px] text-inherit'
      title={title}
      onClick={onClick}
    >
      {children}
    </Button>
  )
}

function Disclosure({ open }: { open: boolean }) {
  return (
    <ChevronRight className={cn('size-3.5 shrink-0 transition-transform', open && 'rotate-90')} />
  )
}

/** Which of the series' characters and terms go out: by default the ones that come up in this
 * chapter and the pinned ones. Each has a box, and All sends them all, as every Send did before.
 * Listed in two fixed groups, so a row stays put when its box changes. Closed to its count until
 * opened, so the list doesn't stand between the model and the estimate. */
function GlossaryPick({
  entries,
  pick,
}: {
  entries: GlossaryEntry[]
  pick: ReturnType<typeof useGlossaryPick>
}) {
  const [open, setOpen] = useState(false)
  const [showOthers, setShowOthers] = useState(false)
  const here = entries.filter((entry) => entry.needed)
  const others = entries.filter((entry) => !entry.needed)
  const going = entries.filter(pick.goes).length
  const othersGoing = others.filter(pick.goes).length
  const row = (entry: GlossaryEntry) => (
    <label
      key={entry.id}
      title={entry.id}
      className='grid grid-cols-[auto_minmax(0,1fr)] items-start gap-x-2.5 px-3 py-1.5 hover:bg-foreground/[0.04]'
    >
      <Checkbox
        checked={pick.goes(entry)}
        onCheckedChange={(on) => pick.tick(entry.id, on === true)}
        className='mt-0.5'
      />
      <span className='min-w-0 truncate text-[13px] leading-5'>
        {entry.english || entry.japanese}
        {entry.english && <span className='text-muted-foreground'> {entry.japanese}</span>}
      </span>
      <span className='col-start-2 text-[12px] leading-4 text-muted-foreground tabular-nums'>
        {[
          entry.term ? 'term' : 'character',
          entry.lines > 0 && `${entry.lines} line${entry.lines === 1 ? '' : 's'}`,
          entry.always_send && 'always',
        ]
          .filter(Boolean)
          .join(' · ')}
      </span>
    </label>
  )
  return (
    <div className='grid gap-2'>
      <div className='flex flex-wrap items-center justify-between gap-x-2 gap-y-1.5'>
        <button
          type='button'
          aria-expanded={open}
          className='flex min-w-0 items-center gap-1.5 text-left text-[13px] font-semibold'
          onClick={() => setOpen(!open)}
        >
          <Disclosure open={open} />
          <span className='min-w-0'>
            Characters &amp; terms{' '}
            <span className='font-normal text-muted-foreground tabular-nums'>
              {going} of {entries.length} go out
            </span>
          </span>
        </button>
        {open && (
          <div className='flex shrink-0 gap-0.5 rounded-lg bg-foreground/[0.04] p-0.5'>
            {[
              { all: false, label: 'What comes up' },
              { all: true, label: 'All' },
            ].map((option) => (
              <button
                key={option.label}
                type='button'
                aria-pressed={pick.all === option.all}
                className='h-6 rounded-md px-2 text-[12px] whitespace-nowrap text-muted-foreground hover:text-foreground aria-pressed:bg-background aria-pressed:font-semibold aria-pressed:text-foreground aria-pressed:shadow-sm'
                onClick={() => pick.set(option.all)}
              >
                {option.label}
              </button>
            ))}
          </div>
        )}
      </div>
      {open && (
        <div className='max-h-72 overflow-y-auto rounded-lg border border-border/80 py-1'>
          {here.length > 0 ? (
            here.map(row)
          ) : (
            <p className='px-3 py-1.5 text-[12px] text-muted-foreground'>
              None comes up in this chapter, and none is set to Always send.
            </p>
          )}
          {others.length > 0 && (
            <button
              type='button'
              className='w-full border-t border-border/60 px-3 py-1.5 text-left text-[12px] text-muted-foreground hover:text-foreground'
              onClick={() => setShowOthers((shown) => !shown)}
            >
              {showOthers ? 'Hide' : 'Show'} the {others.length} not in this chapter
              {othersGoing > 0 && `, ${othersGoing} going anyway`}
            </button>
          )}
          {showOthers && others.map(row)}
        </div>
      )}
    </div>
  )
}

/** How long the Send that started at `started` has run, as 1:23, counted each second. */
export function useElapsed(started: number): string {
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 1000)
    return () => window.clearInterval(timer)
  }, [])
  const seconds = Math.max(0, Math.floor((now - started) / 1000))
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}

/** Stop for the running Send, here and on Send's row while it's closed. A stopped run keeps
 * the calls that ended in the run log, and Write can't use it. */
export function StopSend() {
  const [stopping, setStopping] = useState(false)
  return (
    <Button
      variant='outline'
      size='sm'
      className='h-7 shrink-0 gap-1.5 px-2 text-[12px]'
      disabled={stopping}
      title='Ends the Send now. The calls that ended stay in the run log.'
      onClick={() => {
        setStopping(true)
        void stopSend().catch(() => setStopping(false))
      }}
    >
      {stopping ? <Spinner className='size-3' /> : <Square className='size-3' />} Stop
    </Button>
  )
}

/** How long the running Send has taken and which call it waits on, so a slow Send can be told from
 * a hung one, and its Stop. */
function Running({ started }: { started: number }) {
  const progress = useSendProgress(true).data
  const time = `${useElapsed(started)} so far`
  const waiting =
    progress &&
    `waiting on call ${Math.min(progress.calls + 1, progress.most_calls)} of up to ${progress.most_calls}`
  return (
    <div className='flex min-w-0 items-center gap-2 text-[12px] leading-[17px] text-muted-foreground tabular-nums'>
      <span
        className='min-w-0 flex-1'
        title='A second or third call asks again for lines that failed'
      >
        {[time, waiting].filter(Boolean).join(' · ')}
      </span>
      <StopSend />
    </div>
  )
}

/** The rows shown before *Show all*, once the warning is opened. */
const UNLISTED_SHOWN = 6

/** Words that look like names or terms but aren't in Characters & Terms: a word before an
 * honorific, or katakana on several lines. Send would guess their English afresh in each chapter.
 * *Not a name* is remembered for the series, so no chapter lists the word again. One line with its
 * count until opened: it shows on most chapters, above the estimate. */
function UnlistedNames({ send, onAdd }: { send: ChapterSend; onAdd?: (adding: Adding) => void }) {
  // Hidden at once, while the scan runs again without it.
  const [hidden, setHidden] = useState<string[]>([])
  const words = send.unlisted.filter((word) => !hidden.includes(word.japanese))
  const [open, setOpen] = useState(false)
  const [all, setAll] = useState(false)
  if (words.length === 0) return null
  const shown = all ? words : words.slice(0, UNLISTED_SHOWN)
  const one = words.length === 1
  const action = 'h-6 shrink-0 px-1.5 text-[11px] font-normal'
  return (
    <Warning>
      <button
        type='button'
        aria-expanded={open}
        className='flex min-w-0 items-center justify-between gap-2 text-left'
        onClick={() => setOpen(!open)}
      >
        <span>
          {words.length} {one ? 'name' : 'names'} not in Characters &amp; Terms
        </span>
        <Disclosure open={open} />
      </button>
      {open && (
        <span>
          {one ? 'This word looks' : `These ${words.length} words look`} like a name or a term but{' '}
          {one ? "isn't" : "aren't"} in Characters &amp; Terms, so Send would guess{' '}
          {one ? 'its' : 'their'} English again in every chapter.
        </span>
      )}
      {open && (
        <div className='grid gap-0.5'>
          {shown.map((word) => (
            <div key={word.japanese} className='flex min-w-0 flex-wrap items-center gap-x-1'>
              <span className='mr-auto min-w-0 break-words'>
                <span className='text-[13px] text-foreground'>{word.japanese}</span>{' '}
                <span className='text-muted-foreground tabular-nums'>
                  {[
                    word.honorific && `before ${word.honorific}`,
                    `${word.lines} line${word.lines === 1 ? '' : 's'}`,
                  ]
                    .filter(Boolean)
                    .join(' · ')}
                </span>
              </span>
              <span className='flex shrink-0'>
                {onAdd &&
                  (['character', 'term'] as const).map((kind) => (
                    <Button
                      key={kind}
                      variant='ghost'
                      size='sm'
                      className={action}
                      title={`Add it to Characters & Terms as a ${kind}`}
                      onClick={() => onAdd({ kind, japanese: word.japanese })}
                    >
                      + {kind === 'character' ? 'Character' : 'Term'}
                    </Button>
                  ))}
                <Button
                  variant='ghost'
                  size='sm'
                  className={action}
                  title='Never list it again in this series'
                  onClick={() => {
                    setHidden((words) => [...words, word.japanese])
                    void notAName(send.series, word.japanese).catch(() =>
                      setHidden((words) => words.filter((other) => other !== word.japanese)),
                    )
                  }}
                >
                  Not a name
                </Button>
              </span>
            </div>
          ))}
        </div>
      )}
      {open && words.length > UNLISTED_SHOWN && (
        <button
          type='button'
          className='justify-self-start font-medium underline underline-offset-2'
          onClick={() => setAll(!all)}
        >
          {all ? 'Show fewer' : `Show all ${words.length}`}
        </button>
      )}
    </Warning>
  )
}

/** The characters and terms that come up in the chapter with no English chosen: Send would guess
 * them. Shown only while there are some. The English can be chosen here, as on the series home. */
function MissingNames({ names }: { names: GlossaryEntry[] }) {
  return (
    <Warning>
      <span>
        No English chosen yet for {names.length === 1 ? 'this name' : `these ${names.length}`},
        which come{names.length === 1 ? 's' : ''} up in this chapter: Send would guess.
      </span>
      {names.map((name) => (
        <EnglishField key={name.id} name={name} />
      ))}
    </Warning>
  )
}

function EnglishField({ name }: { name: GlossaryEntry }) {
  const [english, setEnglish] = useState('')
  const [saving, setSaving] = useState(false)
  const [failed, setFailed] = useState<string | null>(null)
  useEffect(() => setFailed(null), [english])
  const save = async () => {
    setSaving(true)
    try {
      await chooseEnglish(name.id, english)
    } catch (error) {
      setFailed(errorText(error))
    } finally {
      setSaving(false)
    }
  }
  return (
    <form
      className='grid grid-cols-[minmax(0,1fr)_minmax(0,7rem)_auto] items-center gap-1.5 text-[13px] text-foreground'
      onSubmit={(event) => {
        event.preventDefault()
        void save()
      }}
    >
      <span className='min-w-0 truncate' title={name.id}>
        {name.japanese || name.id}{' '}
        <span className='text-[12px] text-muted-foreground'>
          {name.term ? 'term' : 'character'}, {name.lines} line{name.lines === 1 ? '' : 's'}
        </span>
      </span>
      <Input
        value={english}
        placeholder='English'
        aria-label={`English for ${name.japanese || name.id}`}
        onChange={(event) => setEnglish(event.target.value)}
        className='h-7.5 bg-background px-2 text-[13px]'
      />
      <Button
        type='submit'
        variant='outline'
        size='sm'
        className='h-7.5 text-[12px]'
        disabled={!english.trim() || saving}
      >
        Save
      </Button>
      {failed && <span className='col-span-3 text-[12px] text-destructive'>{failed}</span>}
    </form>
  )
}
