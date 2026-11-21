'use client'

import { useEffect, useState, type FormEvent } from 'react'

import { call } from '@/lib/backend'
import { pageKey, pagesKey, projectKey, refresh } from '@/lib/queries'
import { commands, type Field, type LineChange, type LineEditSource } from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import { Checkbox } from '@koharu/ui/components/checkbox'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@koharu/ui/components/dialog'
import { Input } from '@koharu/ui/components/input'
import { toast } from '@koharu/ui/components/toast'
import { cn } from '@koharu/ui/lib/utils'

import { plural } from '../series/format'

const key = (change: LineChange) => `${change.edit.layer}:${change.edit.field}`

/** The one batch edit's preview: every line an edit changes, before and after, each with a
 * box to leave it out. The kept edits are applied as one undo step. */
function Changes({
  changes,
  kept,
  setKept,
  busy,
}: {
  changes: LineChange[]
  kept: Set<string>
  setKept: (kept: Set<string>) => void
  busy: boolean
}) {
  const toggle = (change: LineChange, keep: boolean) => {
    const next = new Set(kept)
    if (keep) next.add(key(change))
    else next.delete(key(change))
    setKept(next)
  }
  return (
    <ul className='grid max-h-[50vh] grid-cols-1 gap-1 overflow-y-auto rounded-md border p-1'>
      {changes.map((change) => (
        <li key={key(change)}>
          <label className='flex items-start gap-2 rounded px-2 py-1.5 text-[12px] hover:bg-muted'>
            <Checkbox
              className='mt-0.5'
              checked={kept.has(key(change))}
              onCheckedChange={(checked) => toggle(change, checked)}
              disabled={busy}
            />
            <span className='w-14 shrink-0 font-mono text-[11px] text-muted-foreground'>
              p{String(change.page).padStart(2, '0')} #{change.number}
              {change.edit.field === 'japanese' ? ' ja' : ' en'}
            </span>
            <span className='grid min-w-0 grid-cols-1 gap-0.5 break-words whitespace-pre-wrap'>
              <span className='text-muted-foreground line-through'>
                {change.before || '(none)'}
              </span>
              <span>{change.edit.text || '(none)'}</span>
            </span>
          </label>
        </li>
      ))}
    </ul>
  )
}

async function apply(changes: LineChange[], kept: Set<string>, source: LineEditSource) {
  const edits = changes.filter((change) => kept.has(key(change))).map((change) => change.edit)
  await call(commands.applyLineEdits, edits, source)
  await refresh(projectKey, pagesKey, pageKey)
  toast.add({ type: 'success', title: `Changed ${plural(edits.length, 'line')}` })
}

/** Find and replace in the open chapter's Japanese or English, written as the user. */
export function FindReplaceDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  const [field, setField] = useState<Field>('english')
  const [find, setFind] = useState('')
  const [replace, setReplace] = useState('')
  const [matchCase, setMatchCase] = useState(false)
  const [changes, setChanges] = useState<LineChange[] | null>(null)
  const [kept, setKept] = useState<Set<string>>(new Set())
  const [busy, setBusy] = useState(false)

  // A new search makes the last preview stale.
  useEffect(() => setChanges(null), [field, find, replace, matchCase, open])

  const preview = async (event: FormEvent) => {
    event.preventDefault()
    if (!find || busy) return
    setBusy(true)
    try {
      const found = await call(commands.findLines, {
        field,
        find,
        replace,
        match_case: matchCase,
      })
      setChanges(found)
      setKept(new Set(found.map(key)))
    } catch {
      // The error toast says why.
    } finally {
      setBusy(false)
    }
  }

  const replaceAll = async () => {
    if (!changes || busy) return
    setBusy(true)
    try {
      await apply(changes, kept, 'find_and_replace')
      onClose()
    } catch {
      // The error toast says why.
    } finally {
      setBusy(false)
    }
  }

  if (!open) return null
  return (
    <Dialog open onOpenChange={(next) => !next && !busy && onClose()}>
      <DialogContent className='grid-cols-1 gap-4 p-5 sm:max-w-xl'>
        <DialogHeader>
          <DialogTitle className='text-[15px]'>Find and replace</DialogTitle>
          <DialogDescription className='text-[11px]'>
            In every block of the chapter. Nothing changes until you replace, and then it&apos;s one
            undo step.
          </DialogDescription>
        </DialogHeader>
        <form
          id='find-replace'
          className='grid grid-cols-1 gap-3'
          onSubmit={(event) => void preview(event)}
        >
          <div className='flex gap-1' role='radiogroup' aria-label='Text'>
            {(['english', 'japanese'] as const).map((value) => (
              <Button
                key={value}
                type='button'
                role='radio'
                aria-checked={field === value}
                size='sm'
                variant={field === value ? 'default' : 'outline'}
                onClick={() => setField(value)}
                disabled={busy}
              >
                {value === 'english' ? 'English' : 'Japanese'}
              </Button>
            ))}
          </div>
          <label className='grid grid-cols-1 gap-1.5 text-[11px] font-medium'>
            Find
            <Input
              value={find}
              onChange={(event) => setFind(event.target.value)}
              autoComplete='off'
              autoFocus
              disabled={busy}
              className='h-9 text-[12px]'
            />
          </label>
          <label className='grid grid-cols-1 gap-1.5 text-[11px] font-medium'>
            Replace with
            <Input
              value={replace}
              onChange={(event) => setReplace(event.target.value)}
              autoComplete='off'
              disabled={busy}
              className='h-9 text-[12px]'
            />
          </label>
          <label
            className={cn(
              'flex items-center gap-2 text-[11px]',
              field === 'japanese' && 'text-muted-foreground',
            )}
          >
            <Checkbox
              checked={matchCase}
              onCheckedChange={(checked) => setMatchCase(checked)}
              disabled={busy || field === 'japanese'}
            />
            Match case
          </label>
        </form>
        {changes &&
          (changes.length === 0 ? (
            <p className='text-[12px] text-muted-foreground'>No line would change.</p>
          ) : (
            <Changes changes={changes} kept={kept} setKept={setKept} busy={busy} />
          ))}
        <DialogFooter className='-mx-5 -mb-5 px-5'>
          <Button type='button' variant='outline' onClick={onClose} disabled={busy}>
            Cancel
          </Button>
          {changes && changes.length > 0 ? (
            <Button
              type='button'
              onClick={() => void replaceAll()}
              disabled={busy || kept.size === 0}
            >
              Replace in {plural(kept.size, 'line')}
            </Button>
          ) : (
            <Button type='submit' form='find-replace' disabled={!find || busy}>
              Find
            </Button>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

/** A script's lines that differ from the chapter, to keep or leave out before they're
 * written as the user. */
export function ScriptImportDialog({
  changes,
  onClose,
}: {
  changes: LineChange[] | null
  onClose: () => void
}) {
  const [kept, setKept] = useState<Set<string>>(new Set())
  const [busy, setBusy] = useState(false)

  useEffect(() => setKept(new Set(changes?.map(key) ?? [])), [changes])

  if (!changes) return null
  const save = async () => {
    if (busy) return
    setBusy(true)
    try {
      await apply(changes, kept, 'script')
      onClose()
    } catch {
      // The error toast says why.
    } finally {
      setBusy(false)
    }
  }
  return (
    <Dialog open onOpenChange={(next) => !next && !busy && onClose()}>
      <DialogContent className='grid-cols-1 gap-4 p-5 sm:max-w-xl'>
        <DialogHeader>
          <DialogTitle className='text-[15px]'>Import script</DialogTitle>
          <DialogDescription className='text-[11px]'>
            {changes.length === 0
              ? 'The script has the same text as the chapter.'
              : `${plural(changes.length, 'line')} differ from the chapter. The ones you keep are one undo step.`}
          </DialogDescription>
        </DialogHeader>
        {changes.length > 0 && (
          <Changes changes={changes} kept={kept} setKept={setKept} busy={busy} />
        )}
        <DialogFooter className='-mx-5 -mb-5 px-5'>
          <Button type='button' variant='outline' onClick={onClose} disabled={busy}>
            {changes.length === 0 ? 'Close' : 'Cancel'}
          </Button>
          {changes.length > 0 && (
            <Button type='button' onClick={() => void save()} disabled={busy || kept.size === 0}>
              Change {plural(kept.size, 'line')}
            </Button>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
