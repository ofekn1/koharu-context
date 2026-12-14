'use client'

import { BookOpen, Check, ChevronDown, History } from 'lucide-react'
import { useState, type ReactNode } from 'react'

import { useProject } from '@/lib/queries'
import type { Block } from '@koharu/bridge/protocol'
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@koharu/ui/components/alert-dialog'
import { Button } from '@koharu/ui/components/button'
import { ScrollArea } from '@koharu/ui/components/scroll-area'
import { Spinner } from '@koharu/ui/components/spinner'
import { cn } from '@koharu/ui/lib/utils'

import { useFeature } from '../preferences/features'
import { when } from '../series/format'
import {
  inReadingOrder,
  reviewChapter,
  useArrowSteps,
  useChapterTags,
  useChapterView,
  type ChapterStep,
} from './api'
import { GlossaryDialog, openGlossary } from './GlossaryDialog'
import { HistoryPanel } from './HistoryPanel'
import { LineList } from './LineList'
import { RunsPanel } from './RunsPanel'
import { dollars, runLabel, runModel, STAGE1, useChapterSend, useSendState } from './send'
import { SendPanel, sendWarnings, StopSend, useElapsed } from './SendPanel'
import { NowhereToGo } from './Stepping'
import { whosWho } from './TagFields'
import { FILTERS, FLAG_KINDS, flagged } from './tags'

/** The Chapter tab, in the Agent tab's old place: the chapter's three steps, Review,
 * Send and Write, one open at a time, each saying where it stands while closed: what's
 * running, with its Stop, what failed and how many warnings wait. Review holds the filter, the
 * stepping keys, and the chapter's lines under their pages, where a line's text, type and
 * reviewed mark are changed; its speaker and other tags are Properties'. While Review is
 * open its list fills the tab's height, with the other steps one row each below it. The History
 * sits under the steps, open or closed whatever step is. */
export function ChapterTab() {
  const chapter = useChapterTags().data
  const send = useChapterSend()
  const project = useProject().data
  const filter = useChapterView((state) => state.filter)
  const setFilter = useChapterView((state) => state.setFilter)
  const flagKind = useChapterView((state) => state.flagKind)
  const setFlagKind = useChapterView((state) => state.setFlagKind)
  const reviewing = useChapterView((state) => state.open === 'review')
  const whosWhoOn = useFeature(whosWho)
  const started = useSendState((state) => state.started)
  // The last Send's end, on the chapter it was of, as Send's panel shows it.
  const sent = send.data ? `${send.data.series}/${send.data.chapter}` : null
  const failed = useSendState((state) => (state.sentChapter === sent ? state.error : null))
  const stopped = useSendState((state) =>
    state.sentChapter === sent ? (state.done?.stopped ?? null) : null,
  )
  // The tab stays mounted behind Properties, so the keys step from there too.
  useArrowSteps(Boolean(chapter))

  if (!chapter) {
    return (
      <p className='px-4 py-8 text-center text-[12px] text-muted-foreground'>No chapter is open.</p>
    )
  }

  const blocks = inReadingOrder(chapter)
  const reviewed = blocks.filter((block) => block.tags.reviewed).length
  const counts = {
    all: blocks.length,
    unreviewed: blocks.length - reviewed,
    flagged: blocks.filter((block) => flagged(block)).length,
  }
  const kinds = FLAG_KINDS.map((entry) => ({
    ...entry,
    count: blocks.filter((block) => flagged(block, entry.kind)).length,
  }))
  const share = blocks.length ? reviewed / blocks.length : 0

  const sending = send.data
  const latest = sending?.runs.find((run) => run.variant !== STAGE1)
  const holding = sending?.runs.reduce<(typeof sending.runs)[number] | undefined>(
    (most, run) => (run.held > (most?.held ?? 0) ? run : most),
    undefined,
  )

  const head = (
    <div className='flex min-w-0 items-center gap-2 pb-1'>
      <div className='min-w-0 flex-1'>
        {chapter.series && (
          <p
            className='latin-ellipsis truncate text-[12px] text-muted-foreground'
            title={chapter.series.title}
          >
            {chapter.series.title}
          </p>
        )}
        <h2 className='truncate text-[17px] font-semibold'>
          {chapter.series ? chapter.series.chapter : project?.name}
        </h2>
      </div>
      {chapter.series && (
        <Button
          variant='outline'
          size='sm'
          className='h-8 shrink-0 text-[12px]'
          title="The series' characters and terms"
          onClick={() => openGlossary()}
        >
          <BookOpen className='size-3.5' /> Glossary
        </Button>
      )}
    </div>
  )
  const review = (
    <Step
      id='review'
      fill
      number={1}
      title='Review'
      done={blocks.length > 0 && reviewed === blocks.length}
      status={
        <>
          {reviewed} of {blocks.length} reviewed
          <Waiting count={counts.flagged} what='flagged line' />
        </>
      }
    >
      <div className='h-1.5 overflow-hidden rounded-full bg-muted'>
        <div
          className={cn(
            'h-full rounded-full transition-[width]',
            share === 1 ? 'bg-emerald-500' : 'bg-primary',
          )}
          style={{ width: `${share * 100}%` }}
        />
      </div>
      <div className='@container flex gap-1 rounded-lg bg-foreground/[0.04] p-[3px]'>
        {FILTERS.map((option) => (
          <button
            key={option.filter}
            type='button'
            aria-pressed={filter === option.filter}
            className='h-7.5 min-w-0 flex-auto truncate rounded-md px-1 text-[12px] text-muted-foreground hover:text-foreground aria-pressed:bg-background aria-pressed:font-semibold aria-pressed:text-foreground aria-pressed:shadow-sm'
            onClick={() => setFilter(option.filter)}
          >
            {option.label}{' '}
            <span className='hidden tabular-nums opacity-70 @[16rem]:inline'>
              {counts[option.filter]}
            </span>
          </button>
        ))}
      </div>
      {filter === 'flagged' && (
        <div
          className='flex flex-wrap gap-1'
          title='F and Shift+F go to the next and previous of these lines, from any filter'
        >
          {[{ kind: null, label: 'All', count: counts.flagged }, ...kinds].map((entry) => (
            <button
              key={entry.kind ?? 'all'}
              type='button'
              aria-pressed={flagKind === entry.kind}
              disabled={entry.kind !== null && entry.count === 0 && flagKind !== entry.kind}
              className='h-6 rounded-full border border-border/80 px-2 text-[11px] text-muted-foreground hover:text-foreground disabled:opacity-40 aria-pressed:border-primary/40 aria-pressed:bg-accent aria-pressed:text-foreground'
              onClick={() => setFlagKind(entry.kind)}
            >
              {entry.label} <span className='tabular-nums opacity-70'>{entry.count}</span>
            </button>
          ))}
        </div>
      )}
      <NowhereToGo />
      <LineList chapter={chapter} />
      <ReviewChapter blocks={blocks} />
    </Step>
  )
  const rest = (
    <>
      {!chapter.series ? (
        <p className='px-1 text-[12px] leading-5 text-muted-foreground'>
          {chapter.series_error
            ? `The series didn't load: ${chapter.series_error}`
            : 'Not a chapter of a series, so it has no Send'}
        </p>
      ) : send.error ? (
        <p className='px-1 text-[12px] leading-5 text-destructive'>
          Send didn't load: {send.error instanceof Error ? send.error.message : String(send.error)}
        </p>
      ) : (
        sending && (
          <>
            <Step
              id='send'
              number={2}
              title='Send'
              done={latest !== undefined}
              busy={started !== null}
              action={started !== null && <StopSend />}
              status={
                <>
                  {started !== null ? (
                    <Sending started={started} />
                  ) : failed ? (
                    <span className='text-destructive' title={failed}>
                      Send failed
                    </span>
                  ) : stopped ? (
                    <span className='text-destructive' title={stopped}>
                      Send stopped
                    </span>
                  ) : latest ? (
                    [
                      `Sent ${when(Date.parse(latest.created_at))}`,
                      runModel(latest.variant),
                      dollars(latest.cost_usd),
                    ]
                      .filter(Boolean)
                      .join(' · ')
                  ) : (
                    'Not sent yet'
                  )}
                  <Waiting count={sendWarnings(sending, whosWhoOn)} what='warning' />
                </>
              }
            >
              <SendPanel send={sending} onAdd={openGlossary} />
            </Step>
            <Step
              id='write'
              number={3}
              title='Write'
              done={latest !== undefined && latest.held > 0}
              status={
                latest && latest.held === 0 ? (
                  <span className={AMBER}>! The newest Send isn&apos;t written yet</span>
                ) : holding ? (
                  `Koharu holds ${runLabel(holding)} on ${holding.held} of ${sending.blocks} lines`
                ) : (
                  "Koharu holds no run's English yet"
                )
              }
            >
              <RunsPanel send={sending} />
            </Step>
          </>
        )
      )}
      <HistorySection />
    </>
  )
  const glossary = chapter.series && (
    <GlossaryDialog series={chapter.series.id} title={chapter.series.title} />
  )

  // Review's list scrolls inside itself, so Review takes the tab's whole visible height; the
  // other steps and the History follow below it, as they are, a scroll of the tab away.
  if (reviewing) {
    return (
      <div className='min-h-0 flex-1 overflow-y-auto'>
        <div className='flex h-full min-h-0 flex-col gap-3 p-4 pb-3'>
          {head}
          {review}
        </div>
        <div className='grid grid-cols-1 gap-3 px-4 pb-4'>{rest}</div>
        {glossary}
      </div>
    )
  }
  return (
    <ScrollArea className='min-h-0 flex-1'>
      <div className='grid grid-cols-1 gap-3 p-4'>
        {head}
        {review}
        {rest}
      </div>
      {glossary}
    </ScrollArea>
  )
}

/** The amber of a page row's flag count. */
const AMBER = 'text-amber-700 dark:text-amber-400'

/** How many things wait in a step, after its status: `! 3`, or nothing for none. */
function Waiting({ count, what }: { count: number; what: string }) {
  if (count === 0) return null
  return (
    <>
      {' · '}
      <span
        className={cn(AMBER, 'tabular-nums')}
        title={`${count} ${what}${count === 1 ? '' : 's'}`}
      >
        ! {count}
      </span>
    </>
  )
}

function Sending({ started }: { started: number }) {
  return <span className='tabular-nums'>Sending · {useElapsed(started)} so far</span>
}

/** The chapter's History: not a step, so it opens beside whichever is open, and stays as it was
 * left. Closed, it's one row. */
function HistorySection() {
  const { history, setHistory } = useChapterView()
  return (
    <section className='min-w-0 border-t border-border/80 pt-1'>
      <button
        type='button'
        aria-expanded={history}
        className='flex w-full min-w-0 items-center gap-3 px-3.5 py-3 text-left'
        onClick={() => setHistory(!history)}
      >
        <History className='size-4 shrink-0 text-muted-foreground' />
        <span className='min-w-0 flex-1'>
          <span className='block text-[14px] font-semibold'>History</span>
          <span className='block text-[12px] leading-[17px] text-muted-foreground'>
            Who changed what, and taking it back
          </span>
        </span>
        <ChevronDown
          className={cn(
            'size-4 shrink-0 text-muted-foreground transition-transform',
            history && 'rotate-180',
          )}
        />
      </button>
      {history && (
        <div className='grid min-w-0 grid-cols-1 gap-3.5 px-3.5 pb-3.5'>
          <HistoryPanel />
        </div>
      )}
    </section>
  )
}

/** Marks the whole chapter reviewed. It sits at the end of the step, under the pages, as a
 * link rather than a button, and asks first, saying how many lines it marks and how many it leaves:
 * moving between Review's filters must not mark a chapter by a stray click. A
 * flagged line stays for the user to look at. Once only flagged lines are left it offers them
 * instead, and once every line is reviewed it gives way to the step's done state. */
function ReviewChapter({ blocks }: { blocks: Block[] }) {
  const { setFilter, setFlagKind } = useChapterView()
  const [asking, setAsking] = useState(false)
  const [marking, setMarking] = useState(false)
  const left = blocks.filter((block) => !block.tags.reviewed)
  if (!left.length) return null
  const toMark = left.filter((block) => !flagged(block)).length
  const kept = left.length - toMark
  const lines = (count: number) => (count === 1 ? '1 line' : `${count} lines`)
  const link =
    'text-[12px] leading-[17px] text-muted-foreground underline decoration-muted-foreground/40 underline-offset-2 hover:text-foreground disabled:opacity-50'

  if (!toMark) {
    return (
      <p className='px-2 text-[12px] leading-[17px] text-muted-foreground'>
        Only flagged lines are left to review: {lines(kept)}.{' '}
        <button
          type='button'
          className={link}
          onClick={() => {
            setFilter('flagged')
            setFlagKind(null)
          }}
        >
          Show them
        </button>
      </p>
    )
  }
  return (
    <div className='px-2'>
      <button type='button' className={link} disabled={marking} onClick={() => setAsking(true)}>
        Mark the rest of the chapter reviewed…
      </button>
      <AlertDialog open={asking} onOpenChange={(open) => !marking && setAsking(open)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Mark {lines(toMark)} reviewed?</AlertDialogTitle>
            <AlertDialogDescription>
              Every line of the chapter not reviewed yet
              {kept > 0
                ? `, but the ${lines(kept)} flagged, which stay unreviewed for you to look at`
                : ''}
              . It's one undo step: Undo takes it all back.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={marking}>Cancel</AlertDialogCancel>
            <AlertDialogAction
              disabled={marking}
              onClick={() => {
                setMarking(true)
                void reviewChapter().finally(() => {
                  setMarking(false)
                  setAsking(false)
                })
              }}
            >
              Mark {lines(toMark)} reviewed
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  )
}

/** One step: its number, a tick once done or a spinner while it runs, and where it stands; its
 * body while open. `action` is what a closed step still needs within reach, beside its row. With
 * `fill`, an open step takes the height it's given, for a body that scrolls inside itself. */
function Step({
  id,
  number,
  title,
  status,
  done = false,
  busy = false,
  action,
  fill = false,
  children,
}: {
  id: ChapterStep
  number: number
  title: string
  status: ReactNode
  done?: boolean
  busy?: boolean
  action?: ReactNode
  fill?: boolean
  children: ReactNode
}) {
  const { open, setOpen } = useChapterView()
  const isOpen = open === id
  return (
    <section
      className={cn(
        'min-w-0 rounded-xl border',
        isOpen ? 'border-border bg-background shadow-sm' : 'border-border/60 bg-foreground/[0.02]',
        isOpen && fill && 'flex min-h-0 flex-1 flex-col',
      )}
    >
      <div className='flex min-w-0 shrink-0 items-center'>
        <button
          type='button'
          aria-expanded={isOpen}
          className='flex min-w-0 flex-1 items-center gap-3 p-3.5 text-left'
          onClick={() => setOpen(isOpen ? null : id)}
        >
          <span
            className={cn(
              'flex size-6.5 shrink-0 items-center justify-center rounded-full text-[12px] font-semibold',
              busy
                ? 'bg-foreground/[0.06] text-muted-foreground'
                : done
                  ? 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300'
                  : 'bg-primary text-primary-foreground',
            )}
          >
            {busy ? (
              <Spinner className='size-3.5' />
            ) : done ? (
              <Check className='size-3.5' />
            ) : (
              number
            )}
          </span>
          <span className='min-w-0 flex-1'>
            <span className='block text-[14px] font-semibold'>{title}</span>
            <span className='block text-[12px] leading-[17px] text-muted-foreground'>{status}</span>
          </span>
          {(isOpen || !action) && (
            <ChevronDown
              className={cn(
                'size-4 shrink-0 text-muted-foreground transition-transform',
                isOpen && 'rotate-180',
              )}
            />
          )}
        </button>
        {/* Beside the row's button, not in it: a button can't hold another. */}
        {!isOpen && action && <span className='shrink-0 pr-3.5'>{action}</span>}
      </div>
      {isOpen && (
        <div
          className={cn(
            'min-w-0 gap-3.5 px-3.5 pb-3.5',
            fill ? 'flex min-h-0 flex-1 flex-col *:shrink-0' : 'grid grid-cols-1',
          )}
        >
          {children}
        </div>
      )}
    </section>
  )
}
