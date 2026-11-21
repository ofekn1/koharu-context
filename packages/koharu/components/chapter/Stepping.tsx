'use client'

import { TriangleAlert } from 'lucide-react'

import { useKoharuStore } from '@/lib/store'
import { Button } from '@koharu/ui/components/button'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectSeparator,
  SelectTrigger,
  SelectValue,
} from '@koharu/ui/components/select'
import { cn } from '@koharu/ui/lib/utils'

import { feature, useFeature } from '../preferences/features'
import { inReadingOrder, useChapterTags, useChapterView, type Nowhere } from './api'
import { FILTERS, FLAG_KINDS, matches, type Filter, type FlagKind } from './tags'

/** A filter and flag kind as one picker value: the Flagged filter of one kind is `flagged:<kind>`. */
const valueOf = (filter: Filter, kind: FlagKind | null) =>
  filter === 'flagged' && kind ? `flagged:${kind}` : filter

/** The stepping bar in Properties, which can be turned off on the Features page. */
export const steppingBar = feature({
  key: 'review.stepping-bar',
  title: 'Stepping filter in Properties',
  does: 'hides',
  appears: "Properties, under a line's Type",
  off: "Review's filter is set in the Chapter tab only. A step with nowhere to go still says so.",
  on: false,
})

/** Which lines ↑/↓ and *Reviewed, next* go through, in Properties: Review's own filter, the
 * one the Chapter tab shows, which Properties hides. It's changed or put back to All from here, and
 * says so when a step has nowhere to go. */
export function Stepping() {
  if (!useFeature(steppingBar)) return <NowhereToGo />
  return <SteppingBar />
}

function SteppingBar() {
  const chapter = useChapterTags().data
  const { filter, flagKind, setFilter, setFlagKind } = useChapterView()
  const blocks = chapter ? inReadingOrder(chapter) : []
  const count = (filter: Filter, kind: FlagKind | null = null) =>
    blocks.filter((block) => matches(block, filter, kind)).length
  const kinds = FLAG_KINDS.map((entry) => ({
    ...entry,
    count: count('flagged', entry.kind),
  })).filter((entry) => entry.count > 0 || (filter === 'flagged' && flagKind === entry.kind))
  const filtered = filter !== 'all'
  const label =
    filter === 'flagged' && flagKind
      ? `Flagged · ${FLAG_KINDS.find((entry) => entry.kind === flagKind)?.label}`
      : FILTERS.find((entry) => entry.filter === filter)?.label

  return (
    <div className='grid gap-1'>
      <div
        className={cn(
          'flex min-w-0 items-center gap-1 rounded-md px-1.5 py-0.5',
          filtered && 'bg-accent ring-1 ring-primary/30',
        )}
        title="Review's filter, the same as in the Chapter tab. Stepping skips the lines it doesn't show."
      >
        <span className='shrink-0 text-[9px] text-muted-foreground'>↑↓ step through</span>
        <Select
          value={valueOf(filter, flagKind)}
          onValueChange={(value) => {
            if (!value) return
            const [picked, kind] = String(value).split(':') as [Filter, FlagKind | undefined]
            setFilter(picked)
            if (picked === 'flagged') setFlagKind(kind ?? null)
          }}
        >
          <SelectTrigger
            size='sm'
            aria-label='Lines ↑↓ step through'
            className={cn('h-5 min-w-0 flex-1 text-[10px]', filtered && 'font-medium')}
          >
            <SelectValue>{label}</SelectValue>
          </SelectTrigger>
          <SelectContent>
            {FILTERS.map((entry) => (
              <SelectItem key={entry.filter} value={entry.filter}>
                {entry.label}
                <span className='ml-auto pl-2 text-muted-foreground tabular-nums'>
                  {count(entry.filter)}
                </span>
              </SelectItem>
            ))}
            {kinds.length > 0 && <SelectSeparator />}
            {kinds.map((entry) => (
              <SelectItem key={entry.kind} value={valueOf('flagged', entry.kind)}>
                Flagged · {entry.label}
                <span className='ml-auto pl-2 text-muted-foreground tabular-nums'>
                  {entry.count}
                </span>
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        {filtered && (
          <Button
            type='button'
            variant='ghost'
            size='xs'
            className='h-5 shrink-0 px-1.5 text-[9px]'
            onClick={() => setFilter('all')}
          >
            Show all
          </Button>
        )}
      </div>
      <NowhereToGo />
    </div>
  )
}

/** What the last step had nothing to go to, while the selection is still where it was asked from,
 * with what to do about it: show every line, or flags of any kind for F. */
export function NowhereToGo({ className }: { className?: string }) {
  const nowhere = useChapterView((state) => state.nowhere)
  const { filter, setFilter, setFlagKind } = useChapterView()
  const selected = useKoharuStore((state) => state.selectedLayers)
  if (!nowhere || !sameLayers(nowhere.from, selected)) return null
  // F steps by the Flagged filter's kind from any filter, so All doesn't widen it.
  const widen =
    nowhere.filter === filter && filter !== 'all'
      ? { label: 'Show all lines', go: () => setFilter('all') }
      : nowhere.filter === 'flagged' && nowhere.kind
        ? { label: 'Any flag', go: () => setFlagKind(null) }
        : null
  return (
    <div
      role='status'
      className={cn(
        'flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 rounded-md bg-amber-500/10 px-1.5 py-1 text-[10px] leading-3.5 text-amber-800 dark:text-amber-200',
        className,
      )}
    >
      <TriangleAlert className='size-3 shrink-0' />
      <span className='min-w-0 flex-1'>{nowhereText(nowhere)}</span>
      {widen && (
        <Button
          type='button'
          variant='outline'
          size='xs'
          className='h-5 shrink-0 px-1.5 text-[9px]'
          onClick={widen.go}
        >
          {widen.label}
        </Button>
      )}
    </div>
  )
}

function nowhereText({ filter, kind, from }: Nowhere): string {
  const lines =
    filter === 'unreviewed'
      ? 'unreviewed lines'
      : filter === 'flagged'
        ? kind
          ? `lines flagged ${FLAG_KINDS.find((entry) => entry.kind === kind)?.label}`
          : 'flagged lines'
        : 'lines'
  return from.length === 1 ? `No other ${lines} to step to.` : `No ${lines} to step to.`
}

function sameLayers(left: readonly string[], right: readonly string[]): boolean {
  return left.length === right.length && left.every((layer) => right.includes(layer))
}
