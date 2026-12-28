'use client'

import { Fragment, useRef, type ReactNode } from 'react'

import type { Block, ChapterTags, EntityId, WriteLine, WritePlan } from '@koharu/bridge/protocol'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@koharu/ui/components/dialog'
import { cn } from '@koharu/ui/lib/utils'

import { goToBlock, useChapterTags } from './api'
import { Badge } from './LineList'
import { useSendState } from './send'

/** A run's lines in reading order, each beside what Koharu holds now. It writes and ticks nothing:
 * that stays with the Write step behind it. */
export function RunLinesDialog({
  plan,
  kind,
  label,
  open,
  onOpenChange,
}: {
  plan: WritePlan
  /** Whose English it is: Send's or stage 1's. */
  kind: string
  label: string
  open: boolean
  onOpenChange: (open: boolean) => void
}) {
  const popup = useRef<HTMLDivElement>(null)
  // After an edit the plan can be read before the lines are. A line the plan doesn't list is taken
  // to hold the run's text, so the two have to be of one revision: until then the dialog waits.
  const tags = useChapterTags()
  const chapter = tags.isPlaceholderData ? undefined : tags.data

  // Opened again after going to a line on its page, it carries on from that line. Left to itself,
  // the dialog focuses its first button, which scrolls back to the top.
  const lineLeft = () => {
    const left = useSendState.getState().readTo
    const row = left && popup.current?.querySelector(`[data-line="${left}"]`)
    if (!row) return true
    row.scrollIntoView({ block: 'center' })
    return row.querySelector('button')
  }

  return (
    <Dialog open={open && Boolean(chapter)} onOpenChange={onOpenChange}>
      <DialogContent
        ref={popup}
        initialFocus={lineLeft}
        className='max-h-[88vh] grid-cols-1 grid-rows-[auto_minmax(0,1fr)] gap-3 p-5 sm:max-w-[min(1120px,calc(100%-2rem))]'
      >
        <DialogHeader>
          <DialogTitle className='text-[15px]'>{label}, line by line</DialogTitle>
          <DialogDescription className='text-[12px] leading-5'>
            Only for reading: nothing here changes the chapter. Koharu&apos;s English shows only
            where it isn&apos;t the same. A line&apos;s number closes this and goes to it on its
            page.
          </DialogDescription>
        </DialogHeader>
        {chapter && (
          <Lines plan={plan} chapter={chapter} kind={kind} onLeave={() => onOpenChange(false)} />
        )}
      </DialogContent>
    </Dialog>
  )
}

function Lines({
  plan,
  chapter,
  kind,
  onLeave,
}: {
  plan: WritePlan
  chapter: ChapterTags
  kind: string
  onLeave: () => void
}) {
  const readTo = useSendState((state) => state.readTo)

  const planned = new Map(
    [...plan.write, ...plan.typed, ...plan.agent, ...plan.stale].map((line) => [line.layer, line]),
  )
  const typed = new Set(plan.typed.map((line) => line.layer))
  const agent = new Set(plan.agent.map((line) => line.layer))
  const missing = new Set(plan.no_translation)

  return (
    <div className='overflow-y-auto rounded-lg border border-border/70'>
      <table className='w-full table-fixed text-left text-[13px] leading-[19px]'>
        <colgroup>
          <col className='w-12' />
          <col className='w-[28%]' />
          <col />
          <col />
        </colgroup>
        <thead className='sticky top-0 z-10 bg-popover text-[11px] text-muted-foreground shadow-[0_1px_0_var(--border)]'>
          <tr>
            <th className='px-3 py-2 font-medium'>
              <span className='sr-only'>Line</span>
            </th>
            <th className='px-3 py-2 font-medium'>Japanese</th>
            <th className='px-3 py-2 font-medium'>{kind}</th>
            <th className='px-3 py-2 font-medium'>In Koharu now</th>
          </tr>
        </thead>
        <tbody>
          {chapter.pages.map(
            (page, index) =>
              page.blocks.length > 0 && (
                <Fragment key={page.page}>
                  <tr className='border-t border-border/70 bg-foreground/[0.03]'>
                    <th colSpan={4} className='px-3 py-1 text-[11px] font-semibold'>
                      Page {index + 1}
                    </th>
                  </tr>
                  {page.blocks.map((block, at) => {
                    const line = planned.get(block.layer)
                    const run = runSide(block, line, missing.has(block.layer))
                    return (
                      <tr
                        key={block.layer}
                        data-line={block.layer}
                        className={cn(
                          'border-t border-border/40 align-top',
                          block.layer === readTo && 'bg-accent',
                        )}
                      >
                        <td className='px-3 py-2'>
                          <button
                            type='button'
                            className='block cursor-pointer rounded-[5px] outline-none hover:opacity-80 focus-visible:ring-2 focus-visible:ring-ring'
                            aria-label={`Go to page ${index + 1}, line ${at + 1}`}
                            onClick={() => {
                              useSendState.setState({ readTo: block.layer })
                              onLeave()
                              goToBlock(block)
                            }}
                          >
                            <Badge number={at + 1} type={block.tags.block_type} />
                          </button>
                        </td>
                        <Cell note={line?.sent && `Sent as: ${line.sent}`}>
                          {block.source.trim() ? block.source : <Nothing>—</Nothing>}
                        </Cell>
                        <Cell note={run.note}>
                          {run.none ? <Nothing>{run.none}</Nothing> : run.text}
                        </Cell>
                        <Cell note={by(block.layer, typed, agent)}>{held(block, run.text)}</Cell>
                      </tr>
                    )
                  })}
                </Fragment>
              ),
          )}
        </tbody>
      </table>
    </div>
  )
}

function by(layer: EntityId, typed: Set<EntityId>, agent: Set<EntityId>): string | null {
  if (typed.has(layer)) return 'Typed by you'
  return agent.has(layer) ? 'Written by an agent' : null
}

function Cell({ note, children }: { note?: string | null; children: ReactNode }) {
  return (
    <td className='px-3 py-2 break-words whitespace-pre-line'>
      {children}
      {note && (
        <span className='block text-[11px] leading-4 text-amber-800 dark:text-amber-300'>
          {note}
        </span>
      )}
    </td>
  )
}

/** The run's text for a line, null when it has nothing for it, and what to say of it. A line the
 * plan lists nowhere, with Japanese the run translates, holds the run's text already. */
function runSide(
  block: Block,
  line: WriteLine | undefined,
  missing: boolean,
): { text: string | null; none?: string; note?: string } {
  if (block.tags.block_type === 'not_text') return { text: '', none: 'Cleared (not_text)' }
  if (missing) return { text: null, none: 'No English in this run' }
  if (!block.source.trim()) return { text: null, none: 'Nothing: no Japanese' }
  const text = line ? line.text : (block.translation ?? '')
  if (!block.tags.translate) return { text, note: 'As it is (Translate off)' }
  return { text, none: text ? undefined : '(empty)' }
}

/** What Koharu holds for a line, only where it isn't the run's `text`: blank is the same. */
function held(block: Block, text: string | null): ReactNode {
  const now = block.translation?.trim() ? block.translation : ''
  if (now === text) return <span className='sr-only'>Same</span>
  if (now) return now
  // With nothing on either side there's nothing to compare, so only a screen reader is told.
  return text === null ? (
    <span className='sr-only'>Nothing yet</span>
  ) : (
    <Nothing>Nothing yet</Nothing>
  )
}

function Nothing({ children }: { children: ReactNode }) {
  return <span className='text-muted-foreground'>{children}</span>
}
