'use client'

import { BookOpenText, PenLine } from 'lucide-react'
import { useEffect, useState } from 'react'

import { pagesKey, queryClient } from '@/lib/queries'
import type {
  ChapterSend,
  EntityId,
  NeedsOcr,
  PageSummary,
  WriteLine,
  WritePlan,
} from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import { Checkbox } from '@koharu/ui/components/checkbox'

import { errorText } from '../series/format'
import { cachedChapterTags, goToLayer } from './api'
import { RunLinesDialog } from './RunLines'
import {
  dollars,
  runKind,
  runLabel,
  runModel,
  STAGE1,
  useSendState,
  useWritePlan,
  writeRun,
} from './send'

/** The page a text layer is on, counted from 1. */
function pageOf(layer: EntityId): number | null {
  const pages = cachedChapterTags()?.pages ?? []
  const index = pages.findIndex((page) => page.blocks.some((block) => block.layer === layer))
  return index < 0 ? null : index + 1
}

/** The pages of `lines`, once each, as links to the first line on the page. */
export function PageLinks({ lines }: { lines: NeedsOcr[] }) {
  const pages = new Map<number, EntityId>()
  for (const line of lines) if (!pages.has(line.page)) pages.set(line.page, line.layer)
  return (
    <>
      {[...pages].map(([page, layer], index) => (
        <span key={layer}>
          {index > 0 && ', '}
          <button
            type='button'
            className='underline underline-offset-2'
            // The chapter's tags can be a revision behind and miss a new line: the pages list is
            // read afresh after every edit, so the page is still turned to.
            onClick={() =>
              goToLayer(layer, queryClient.getQueryData<PageSummary[]>(pagesKey)?.[page - 1]?.id)
            }
          >
            p{page}
          </button>
        </span>
      ))}
    </>
  )
}

/** The chapter's runs, Send's on every model and stage 1's, and writing one's English into Koharu. */
export function RunsPanel({ send }: { send: ChapterSend }) {
  const { run, setRun } = useSendState()
  // The newest Send run, on any model, until the user picks another.
  const newest = send.runs.find((summary) => summary.variant !== STAGE1)?.run ?? null
  const shown =
    send.runs.find((summary) => summary.run === run) ??
    send.runs.find((summary) => summary.run === newest)

  if (!send.runs.length && !send.unreadable_runs.length) {
    return (
      <p className='text-[12px] leading-5 text-muted-foreground'>
        No runs yet. The first Send keeps stage 1's text as a run before it.
      </p>
    )
  }

  return (
    <>
      {(send.typed > 0 || send.empty > 0) && (
        <p className='text-[12px] leading-[17px] text-muted-foreground'>
          {send.typed > 0 && `You typed ${send.typed} lines yourself.`}
          {send.typed > 0 && send.empty > 0 && ' '}
          {send.empty > 0 && `${send.empty} have no translation.`}
        </p>
      )}
      <div className='grid gap-2'>
        {send.runs.map((summary) => (
          <button
            key={summary.run}
            type='button'
            aria-pressed={shown?.run === summary.run}
            title={summary.run}
            className='grid min-w-0 gap-0.5 rounded-lg border border-border/80 px-3 py-2.5 text-left hover:bg-foreground/[0.03] aria-pressed:border-primary/40 aria-pressed:bg-accent'
            onClick={() => setRun(summary.run)}
          >
            <span className='flex min-w-0 flex-wrap items-baseline justify-between gap-x-2 text-[13px]'>
              <span className='font-semibold'>{runLabel(summary)}</span>
              {summary.held > 0 && (
                <span className='shrink-0 text-[12px] text-emerald-700 tabular-nums dark:text-emerald-400'>
                  in Koharu: {summary.held}
                </span>
              )}
            </span>
            <span className='text-[12px] text-muted-foreground tabular-nums'>
              {[
                `${summary.translated} of ${summary.blocks} lines`,
                summary.variant !== STAGE1 && dollars(summary.cost_usd, 4),
                runModel(summary.variant),
                summary.glossary !== null && `${summary.glossary} names`,
              ]
                .filter(Boolean)
                .join(' · ')}
            </span>
          </button>
        ))}
      </div>
      {send.unreadable_runs.map((run) => (
        <p key={run} className='text-[12px] leading-[17px] break-all text-destructive'>
          Didn&apos;t load {run}
        </p>
      ))}
      {shown && <WritePanel run={shown.run} kind={runKind(shown)} label={runLabel(shown)} />}
      <p className='text-[11px] leading-4 break-all text-muted-foreground'>
        Each run and its log of every call are in {send.runs_folder}
      </p>
    </>
  )
}

function WritePanel({ run, kind, label }: { run: string; kind: string; label: string }) {
  const plan = useWritePlan(run)
  const { overwrite, tick } = useSendState()
  const [reading, setReading] = useState(false)
  const [writing, setWriting] = useState(false)
  const [result, setResult] = useState<string | null>(null)
  // Another run, picked or just sent, starts closed: its lines never take the place of the ones
  // being read.
  useEffect(() => {
    setResult(null)
    setReading(false)
  }, [run])

  if (plan.error) return <p className='text-[12px] text-destructive'>{errorText(plan.error)}</p>
  if (!plan.data) return null
  const { write, typed, agent, stale } = plan.data
  // A stale line holding this run's English already has nothing to write.
  const ticked = [...typed, ...agent, ...stale.filter((line) => line.held !== line.text)].filter(
    (line) => overwrite.includes(line.layer),
  )
  const count = write.length + ticked.length

  const go = async () => {
    setWriting(true)
    setResult(null)
    try {
      const done = await writeRun(
        run,
        ticked.map((line) => line.layer),
      )
      const of = [
        done.typed && `${done.typed} typed by you`,
        done.agent && `${done.agent} an agent wrote`,
        done.stale && `${done.stale} stale`,
      ].filter(Boolean)
      setResult(
        `Wrote ${done.written} line${done.written === 1 ? '' : 's'}${
          of.length ? `, ${of.join(' and ')}` : ''
        }. Undo takes it all back.`,
      )
    } catch (error) {
      setResult(errorText(error))
    } finally {
      setWriting(false)
    }
  }

  return (
    <div className='grid gap-2 border-t border-border/80 pt-3.5'>
      <span className='text-[13px] font-semibold'>Write {label} to Koharu</span>
      <Summary plan={plan.data} />
      <Button variant='outline' className='text-[13px]' onClick={() => setReading(true)}>
        <BookOpenText className='size-3.5' />
        Read its lines
      </Button>
      <RunLinesDialog
        plan={plan.data}
        kind={kind}
        label={label}
        open={reading}
        onOpenChange={setReading}
      />
      {stale.length > 0 && (
        <div className='grid gap-1.5'>
          <span className='text-[12px] leading-[17px] text-amber-800 dark:text-amber-300'>
            {stale.length} line{stale.length === 1 ? "'s" : "s'"} Japanese changed since this run
            was sent, so its English is for the old Japanese. They're kept unless you tick them.
          </span>
          {stale.map((line) => (
            <StaleLine
              key={line.layer}
              line={line}
              checked={overwrite.includes(line.layer)}
              onChange={(on) => tick(line.layer, on)}
            />
          ))}
        </div>
      )}
      {typed.length > 0 && (
        <div className='grid gap-1.5'>
          <span className='text-[12px] leading-[17px] text-muted-foreground'>
            You typed {typed.length} of these lines yourself: they're kept unless you tick them.
          </span>
          {typed.map((line) => (
            <KeptLine
              key={line.layer}
              line={line}
              by='yours'
              checked={overwrite.includes(line.layer)}
              onChange={(on) => tick(line.layer, on)}
            />
          ))}
        </div>
      )}
      {agent.length > 0 && (
        <div className='grid gap-1.5'>
          <span className='text-[12px] leading-[17px] text-muted-foreground'>
            An agent wrote {agent.length} of these lines: they&apos;re kept unless you tick them.
          </span>
          {agent.map((line) => (
            <KeptLine
              key={line.layer}
              line={line}
              by="the agent's"
              checked={overwrite.includes(line.layer)}
              onChange={(on) => tick(line.layer, on)}
            />
          ))}
        </div>
      )}
      <Button
        variant={count ? 'default' : 'secondary'}
        className='h-auto min-h-9.5 py-2 text-[13px] font-semibold whitespace-normal'
        disabled={!count || writing}
        onClick={() => void go()}
      >
        <PenLine className='size-3.5' />
        {count ? `Write ${count} line${count === 1 ? '' : 's'}, one undo step` : 'Nothing to write'}
      </Button>
      {result && <p className='text-[12px] leading-5'>{result}</p>}
    </div>
  )
}

function Summary({ plan }: { plan: WritePlan }) {
  const of = (kind: WriteLine['kind']) => plan.write.filter((line) => line.kind === kind).length
  const parts = [
    `${of('english')} English`,
    of('as_is') && `${of('as_is')} as they are (Translate off)`,
    of('clear') && `${of('clear')} cleared (not_text)`,
  ].filter(Boolean)
  return (
    <div className='grid gap-1 text-[13px] leading-[19px]'>
      <span>
        {plan.write.length ? `Replaces ${parts.join(', ')}.` : 'Nothing to replace.'}{' '}
        <span className='text-muted-foreground'>{plan.unchanged} already hold it.</span>
      </span>
      {plan.no_translation.length > 0 && (
        <span className='text-[12px] leading-[17px] text-amber-800 dark:text-amber-300'>
          The run has no English for {plan.no_translation.length} line
          {plan.no_translation.length === 1 ? '' : 's'}, which keep what they hold:{' '}
          {plan.no_translation.slice(0, 8).map((layer) => (
            <button
              key={layer}
              type='button'
              className='mr-1 underline underline-offset-2'
              onClick={() => goToLayer(layer)}
            >
              p{pageOf(layer) ?? '?'}
            </button>
          ))}
          {plan.no_translation.length > 8 && ' …'}
        </span>
      )}
      {plan.no_japanese.length > 0 && (
        <span className='text-[12px] leading-[17px] text-amber-800 dark:text-amber-300'>
          {plan.no_japanese.length} line{plan.no_japanese.length === 1 ? ' has' : 's have'} no
          Japanese, so nothing is written to {plan.no_japanese.length === 1 ? 'it' : 'them'}. Run
          OCR first: <PageLinks lines={plan.no_japanese} />
        </span>
      )}
      {plan.unchecked > 0 && (
        <span className='text-[12px] leading-[17px] text-muted-foreground'>
          {plan.unchecked} line{plan.unchecked === 1 ? '' : 's'} can&apos;t be checked for changed
          Japanese: the run is stage 1&apos;s, or older than Send recording it.
        </span>
      )}
    </div>
  )
}

function StaleLine({
  line,
  checked,
  onChange,
}: {
  line: WriteLine
  checked: boolean
  onChange: (on: boolean) => void
}) {
  const written = line.held === line.text
  return (
    <div className='grid grid-cols-[auto_minmax(0,1fr)] gap-2.5 text-[12px] leading-[17px]'>
      {written ? (
        <span className='mt-0.5 size-4' />
      ) : (
        <Checkbox
          checked={checked}
          onCheckedChange={(on) => onChange(on === true)}
          aria-label="Write the run's English for the old Japanese"
          className='mt-0.5'
        />
      )}
      <button type='button' className='min-w-0 text-left' onClick={() => goToLayer(line.layer)}>
        <span className='block truncate'>
          <span className='text-muted-foreground'>p{line.page} sent as:</span> {line.sent}
        </span>
        <span className='block truncate'>
          <span className='text-muted-foreground'>
            {written ? 'Koharu holds the run’s:' : 'the run’s:'}
          </span>{' '}
          {line.text || '(cleared)'}
        </span>
      </button>
    </div>
  )
}

/** A line the user typed or an agent wrote, which the run would replace if ticked. */
function KeptLine({
  line,
  by,
  checked,
  onChange,
}: {
  line: WriteLine
  by: 'yours' | "the agent's"
  checked: boolean
  onChange: (on: boolean) => void
}) {
  return (
    <div className='grid grid-cols-[auto_minmax(0,1fr)] gap-2.5 text-[12px] leading-[17px]'>
      <Checkbox
        checked={checked}
        onCheckedChange={(on) => onChange(on === true)}
        aria-label={
          by === 'yours' ? 'Replace the line you typed' : 'Replace the line the agent wrote'
        }
        className='mt-0.5'
      />
      <button type='button' className='min-w-0 text-left' onClick={() => goToLayer(line.layer)}>
        <span className='block truncate'>
          <span className='text-muted-foreground'>
            p{line.page} {by}:
          </span>{' '}
          {line.held}
        </span>
        <span className='block truncate'>
          <span className='text-muted-foreground'>the run's:</span> {line.text || '(cleared)'}
        </span>
      </button>
    </div>
  )
}
