'use client'

import { useQuery } from '@tanstack/react-query'
import { ChevronRight, History as HistoryIcon, Undo2 } from 'lucide-react'
import { useState } from 'react'

import { pageKey, pagesKey, projectKey, refresh, useProject } from '@/lib/queries'
import {
  commands,
  type BlockChange,
  type By,
  type Changes,
  type Entry,
  type FieldValue,
  type PageChanges,
} from '@koharu/bridge/protocol'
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
import { cn } from '@koharu/ui/lib/utils'

import { errorText, plural, when } from '../series/format'
import { goToLayer, goToPage } from './api'

/** How many entries a load adds: each is read at both its edges, so a few dozen at a time. */
const PAGE = 30

type Filter = 'all' | 'user' | 'agent'

const FILTERS: { filter: Filter; label: string }[] = [
  { filter: 'all', label: 'All' },
  { filter: 'user', label: 'You' },
  { filter: 'agent', label: 'Agent' },
]

const BADGES: Record<By, { label: string; className: string }> = {
  user: { label: 'You', className: 'bg-sky-500/15 text-sky-800 dark:text-sky-300' },
  koharu: { label: 'Koharu', className: 'bg-foreground/[0.08] text-muted-foreground' },
  agent: { label: 'Agent', className: 'bg-violet-500/15 text-violet-800 dark:text-violet-300' },
}

const FIELDS: Record<string, string> = {
  japanese: 'Japanese',
  english: 'English',
  type: 'type',
  speaker: 'speaker',
  spoken_to: 'spoken to',
  talked_about: 'talked about',
  reviewed: 'reviewed',
  no_translate: 'Translate off',
  flagged: 'flags',
}

// The panel prints its own failures, so its commands don't go through `call` and its toast.
// Every change moves the revision on and refreshes the project query, the user's in the window and an
// agent's over MCP alike (through the project channel), so the revision in the key keeps it fresh.
function useChapterHistory(limit: number) {
  const project = useProject().data
  const name = project?.name ?? null
  return useQuery({
    queryKey: ['cfmt-chapter-history', name, project?.revision ?? null, limit],
    queryFn: () => commands.chapterHistory(limit),
    enabled: Boolean(project),
    gcTime: 10_000,
    placeholderData: (previous, previousQuery) =>
      previousQuery?.queryKey[1] === name ? previous : undefined,
  })
}

/** The chapter's history, newest first: who changed what, and taking a change back. */
export function HistoryPanel() {
  const [limit, setLimit] = useState(PAGE)
  const [filter, setFilter] = useState<Filter>('all')
  const [open, setOpen] = useState<number | null>(null)
  const [restoring, setRestoring] = useState<Entry | null>(null)
  const history = useChapterHistory(limit)

  if (history.error) {
    return <p className='text-[12px] text-destructive'>{errorText(history.error)}</p>
  }
  const data = history.data
  if (!data) return <p className='text-[12px] text-muted-foreground'>Reading the history…</p>
  if (!data.entries.length) {
    return (
      <p className='text-[12px] leading-5 text-muted-foreground'>
        Nothing changed since the history started, at revision {data.start}.
      </p>
    )
  }
  const shown = data.entries.filter(
    (entry) =>
      filter === 'all' || (filter === 'agent' ? entry.actor === 'agent' : entry.actor !== 'agent'),
  )

  return (
    <>
      <div className='flex gap-1 rounded-lg bg-foreground/[0.04] p-[3px]'>
        {FILTERS.map((option) => (
          <button
            key={option.filter}
            type='button'
            aria-pressed={filter === option.filter}
            className='h-7.5 min-w-0 flex-auto truncate rounded-md px-1 text-[12px] text-muted-foreground hover:text-foreground aria-pressed:bg-background aria-pressed:font-semibold aria-pressed:text-foreground aria-pressed:shadow-sm'
            onClick={() => setFilter(option.filter)}
          >
            {option.label}
          </button>
        ))}
      </div>
      <div className='grid gap-1'>
        {shown.map((entry) => (
          <Row
            key={entry.revision}
            entry={entry}
            open={open === entry.revision}
            onToggle={() => setOpen(open === entry.revision ? null : entry.revision)}
            onRestore={() => setRestoring(entry)}
          />
        ))}
        {!shown.length && (
          <p className='px-1 text-[12px] text-muted-foreground'>
            None of the {plural(data.entries.length, 'change')} shown is{' '}
            {filter === 'agent' ? "an agent's" : 'yours'}.
          </p>
        )}
      </div>
      {data.more && (
        <Button
          variant='outline'
          size='sm'
          className='h-8 text-[12px]'
          disabled={history.isFetching}
          onClick={() => setLimit(limit + PAGE)}
        >
          Show older
        </Button>
      )}
      <RestoreDialog
        entry={restoring}
        // Every entry newer than the one restored to is loaded: the list is newest first.
        later={restoring ? data.entries.filter((entry) => entry.revision > restoring.from) : []}
        onClose={() => setRestoring(null)}
      />
    </>
  )
}

function Row({
  entry,
  open,
  onToggle,
  onRestore,
}: {
  entry: Entry
  open: boolean
  onToggle: () => void
  onRestore: () => void
}) {
  const badge = BADGES[entry.actor]
  return (
    <div
      className={cn(
        'min-w-0 rounded-lg border',
        open ? 'border-border bg-background' : 'border-transparent',
      )}
    >
      <button
        type='button'
        aria-expanded={open}
        title={`Revision ${entry.from} → ${entry.revision}`}
        className='grid w-full min-w-0 grid-cols-[auto_minmax(0,1fr)] gap-x-2 rounded-lg px-2 py-1.5 text-left hover:bg-foreground/[0.04]'
        onClick={onToggle}
      >
        <ChevronRight
          className={cn(
            'mt-[3px] size-3.5 text-muted-foreground transition-transform',
            open && 'rotate-90',
          )}
        />
        <span className='grid min-w-0 gap-0.5'>
          <span className='flex min-w-0 items-baseline gap-1.5 text-[13px]'>
            <span className='shrink-0 text-[12px] text-muted-foreground tabular-nums'>
              {time(entry.time)}
            </span>
            <span
              className={cn(
                'shrink-0 rounded px-1.5 text-[11px] leading-[17px] font-semibold',
                badge.className,
              )}
            >
              {badge.label}
            </span>
            <span className='min-w-0 truncate font-semibold'>{headline(entry)}</span>
          </span>
          <span className='truncate text-[12px] text-muted-foreground'>{summary(entry)}</span>
          {entry.reason && (
            <span className='line-clamp-2 text-[12px] leading-[17px] text-muted-foreground italic'>
              {entry.reason}
            </span>
          )}
          {entry.error && (
            <span className='line-clamp-2 text-[12px] leading-[17px] text-destructive'>
              {entry.error}
            </span>
          )}
        </span>
      </button>
      {open && <Details entry={entry} onRestore={onRestore} />}
    </div>
  )
}

function Details({ entry, onRestore }: { entry: Entry; onRestore: () => void }) {
  const project = useProject().data
  // An entry never changes once made; this gives all its block changes, past the list's first.
  const whole = useQuery({
    queryKey: ['cfmt-history-entry', project?.name ?? null, entry.revision],
    queryFn: () => commands.historyEntry(entry.revision),
    staleTime: Infinity,
  })
  const [busy, setBusy] = useState(false)
  const [result, setResult] = useState<{ text: string; since?: Changes } | null>(null)
  const shown = whole.data ?? entry

  const undo = async () => {
    setBusy(true)
    setResult(null)
    try {
      const reverted = await commands.revert(entry.revision)
      if (reverted.kind === 'done') {
        setResult({ text: 'Taken back, as one undo step.' })
        await refresh(projectKey, pagesKey, pageKey)
      } else {
        const changed = blockChanges(reverted.since)
        setResult({
          text: changed.length
            ? `Can't undo just this: a later change edited ${changed.length === 1 ? 'this block' : `${changed.length} of these blocks`} again. Now:`
            : `Can't undo just this: a later change edited the same thing again (${reverted.reason}).`,
          since: reverted.since,
        })
      }
    } catch (error) {
      setResult({ text: errorText(error) })
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className='grid min-w-0 gap-2 px-2 pt-0.5 pb-2.5'>
      <Pages changes={shown} />
      {whole.error && <p className='text-[12px] text-destructive'>{errorText(whole.error)}</p>}
      <div className='flex flex-wrap gap-1.5'>
        <Button
          variant='outline'
          size='sm'
          className='h-7.5 text-[12px]'
          disabled={busy}
          onClick={() => void undo()}
        >
          <Undo2 className='size-3.5' /> Undo just this
        </Button>
        <Button
          variant='outline'
          size='sm'
          className='h-7.5 text-[12px]'
          disabled={busy}
          onClick={onRestore}
        >
          <HistoryIcon className='size-3.5' /> Restore to before this
        </Button>
      </div>
      {result && (
        <div className='grid gap-1 text-[12px] leading-[17px]'>
          <p className={result.since ? 'text-amber-800 dark:text-amber-300' : undefined}>
            {result.text}
          </p>
          {result.since && <Pages changes={result.since} />}
          {result.since && (
            <p className='text-muted-foreground'>
              Restore to before this takes back everything after it too.
            </p>
          )}
        </div>
      )}
    </div>
  )
}

/** Each page an entry touched, one line each, with its blocks' changes under it. */
function Pages({ changes }: { changes: Changes }) {
  const pages = changes.pages
  return (
    <div className='grid min-w-0 gap-1.5'>
      {pages.map((page) => (
        <div key={page.page} className='grid min-w-0 gap-0.5'>
          <button
            type='button'
            className='flex min-w-0 items-baseline gap-2 text-left text-[12px] hover:underline'
            onClick={() => goToPage(page.page)}
          >
            <span className='shrink-0 font-semibold'>{page.label}</span>
            <span className='truncate text-muted-foreground'>{counts(page)}</span>
          </button>
          {page.blocks.map((block) => (
            <Block key={`${block.id}-${block.field}`} page={page} block={block} />
          ))}
        </div>
      ))}
      {changes.project.length > 0 && (
        <p className='text-[12px] text-muted-foreground'>
          The project's {changes.project.join(', ')}
        </p>
      )}
    </div>
  )
}

function Block({ page, block }: { page: PageChanges; block: BlockChange }) {
  return (
    <button
      type='button'
      title={`Select block ${block.block} on ${page.label}`}
      className='grid min-w-0 grid-cols-[auto_minmax(0,1fr)] gap-x-2 rounded-md py-0.5 pl-2 text-left text-[12px] leading-[17px] hover:bg-foreground/[0.04]'
      onClick={() => goToLayer(block.id, page.page)}
    >
      <span className='text-muted-foreground tabular-nums'>#{block.block}</span>
      <span className='min-w-0'>
        <span className='text-muted-foreground'>{FIELDS[block.field] ?? block.field}</span>{' '}
        <span className='break-words'>
          <span className='text-muted-foreground line-through decoration-foreground/30'>
            {value(block.before)}
          </span>{' '}
          → {value(block.after)}
        </span>
        {/* Its own reason, when the call gave one per line. */}
        {block.reason && (
          <span className='block text-muted-foreground italic'>{block.reason}</span>
        )}
      </span>
    </button>
  )
}

function RestoreDialog({
  entry,
  later,
  onClose,
}: {
  entry: Entry | null
  later: Entry[]
  onClose: () => void
}) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const agent = later.filter((other) => other.actor === 'agent').length

  const restore = async () => {
    if (!entry) return
    setBusy(true)
    setError(null)
    try {
      await commands.restoreTo(entry.from)
      await refresh(projectKey, pagesKey, pageKey)
      onClose()
    } catch (failure) {
      setError(errorText(failure))
    } finally {
      setBusy(false)
    }
  }

  return (
    <AlertDialog
      open={entry !== null}
      onOpenChange={(open) => {
        if (!open && !busy) {
          setError(null)
          onClose()
        }
      }}
    >
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>Restore to before this?</AlertDialogTitle>
          <AlertDialogDescription>
            It undoes {plural(later.length, 'change')}, this one and every one after it
            {agent > 0 && `, ${agent} of them the agent's`}, and brings the chapter back to how it
            was at revision {entry?.from}. The restore is one undo step itself: Undo puts them all
            back.
          </AlertDialogDescription>
        </AlertDialogHeader>
        {error && <p className='text-[13px] text-destructive'>{error}</p>}
        <AlertDialogFooter>
          <AlertDialogCancel disabled={busy}>Cancel</AlertDialogCancel>
          <AlertDialogAction disabled={busy} onClick={() => void restore()}>
            Restore
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}

/** Today's as its time, older ones with their date too. */
function time(rfc3339: string): string {
  const date = new Date(rfc3339)
  if (Number.isNaN(date.getTime())) return ''
  const today = new Date().toDateString() === date.toDateString()
  return today
    ? date.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })
    : when(date.getTime())
}

/** "Translate p001–p008", "Edit translation p004", or what an undo or restore took back. */
function headline(entry: Entry): string {
  if (entry.restores_to !== null) return `${entry.action} to revision ${entry.restores_to}`
  const pages = entry.pages
  const first = pages[0]?.label
  const last = pages.at(-1)?.label
  const span = !first ? '' : first === last ? first : `${first}–${last}`
  return [entry.action, span].filter(Boolean).join(' ')
}

/** "stopped after 7 · 3 English, inpaint": how a run ended, then what changed. */
function summary(entry: Entry): string {
  const commits = entry.commits
  const ended =
    entry.outcome === 'stopped'
      ? `stopped after ${commits}`
      : entry.outcome === 'failed'
        ? `failed after ${commits}`
        : null
  const fields = new Map<string, number>()
  const others = new Map<string, number>()
  for (const page of entry.pages) {
    for (const block of page.blocks) {
      fields.set(block.field, (fields.get(block.field) ?? 0) + 1)
    }
    for (const [what, count] of Object.entries(page.counts)) {
      const field = /^(\w+) changes$/.exec(what)?.[1]
      if (field) fields.set(field, (fields.get(field) ?? 0) + count)
      else others.set(what, (others.get(what) ?? 0) + count)
    }
  }
  const changed = [
    ...[...fields].map(([field, count]) => `${count} ${FIELDS[field] ?? field}`),
    ...[...others].map(([what, count]) => (count === 1 ? what : `${what} ×${count}`)),
    ...entry.project,
  ]
  const undid = entry.undoes.length
    ? `undoes ${entry.undoes.length === 1 ? `revision ${entry.undoes[0]}` : plural(entry.undoes.length, 'revision')}`
    : entry.redoes.length
      ? 'redo'
      : null
  return [ended, undid, changed.join(', ') || 'no visible change'].filter(Boolean).join(' · ')
}

function counts(page: PageChanges): string {
  return Object.entries(page.counts)
    .map(([what, count]) => (count === 1 ? what : `${what} ×${count}`))
    .join(', ')
}

function blockChanges(changes: Changes): BlockChange[] {
  return changes.pages.flatMap((page) => page.blocks)
}

function value(json: FieldValue): string {
  if (json === null || json === '') return '(none)'
  if (typeof json === 'string') return `“${json}”`
  if (typeof json === 'boolean') return json ? 'yes' : 'no'
  return json.length ? json.join(', ') : '(none)'
}
