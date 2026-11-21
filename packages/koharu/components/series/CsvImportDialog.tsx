'use client'

import { useState } from 'react'

import { call } from '@/lib/backend'
import { commands, type CastImport } from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@koharu/ui/components/dialog'
import { toast } from '@koharu/ui/components/toast'

import { plural } from './format'

/** A Characters & Terms CSV read against the series: every change it makes, before it's
 * saved. The save is the usual one, so `.backup\` keeps the file it replaces. */
export function CsvImportDialog({
  series,
  read,
  onClose,
  onSaved,
}: {
  series: string
  read: CastImport | null
  onClose: () => void
  onSaved: () => Promise<void>
}) {
  const [busy, setBusy] = useState(false)
  if (!read) return null
  const { changes } = read
  const added = changes.filter((change) => change.field === null).length

  const save = async () => {
    if (busy) return
    setBusy(true)
    try {
      await call(commands.saveSeriesCast, series, read.characters, read.terms)
      await onSaved()
      toast.add({ type: 'success', title: `Saved ${plural(changes.length, 'change')}` })
      onClose()
    } catch {
      // The error toast says why.
    } finally {
      setBusy(false)
    }
  }

  return (
    <Dialog open onOpenChange={(next) => !next && !busy && onClose()}>
      <DialogContent className='grid-cols-1 gap-4 p-5 sm:max-w-2xl'>
        <DialogHeader>
          <DialogTitle className='text-[15px]'>Import Characters &amp; Terms</DialogTitle>
          <DialogDescription className='text-[11px]'>
            {changes.length === 0
              ? 'The file has the same Characters & Terms as the series.'
              : `${plural(changes.length, 'change')}${added ? `, ${added} of them new entries` : ''}. Entries the file doesn't have stay as they are.`}
          </DialogDescription>
        </DialogHeader>
        {changes.length > 0 && (
          <ul className='grid max-h-[50vh] grid-cols-1 gap-1 overflow-y-auto rounded-md border p-1'>
            {changes.map((change) => (
              <li
                key={`${change.kind}:${change.id}:${change.field ?? ''}`}
                className='flex items-start gap-2 rounded px-2 py-1.5 text-[12px]'
              >
                <span className='w-40 shrink-0 font-mono text-[11px] break-words text-muted-foreground'>
                  {change.kind} {change.id}
                  {change.field ? ` · ${change.field}` : ' · new'}
                </span>
                <span className='grid min-w-0 grid-cols-1 gap-0.5 break-words whitespace-pre-wrap'>
                  {change.field !== null && (
                    <span className='text-muted-foreground line-through'>
                      {change.before || '(none)'}
                    </span>
                  )}
                  <span>{change.after || '(none)'}</span>
                </span>
              </li>
            ))}
          </ul>
        )}
        <DialogFooter className='-mx-5 -mb-5 px-5'>
          <Button type='button' variant='outline' onClick={onClose} disabled={busy}>
            {changes.length === 0 ? 'Close' : 'Cancel'}
          </Button>
          {changes.length > 0 && (
            <Button type='button' onClick={() => void save()} disabled={busy}>
              Save {plural(changes.length, 'change')}
            </Button>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
