'use client'

import { getCurrentWindow } from '@tauri-apps/api/window'
import { CircleAlert } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'

import {
  AlertDialog,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogMedia,
  AlertDialogTitle,
} from '@koharu/ui/components/alert-dialog'
import { Button } from '@koharu/ui/components/button'

import { saveAllDrafts, unsavedDrafts, useUnsaved, type Unsaved } from './api'

/** What the question is doing once answered: saving the drafts, or closing the window. */
type Action = 'saving' | 'closing' | null

/** Asks before the window closes on unsaved series edits: Save all, Don't save or Cancel. Every
 * close comes here first (the title bar's button, Alt+F4) and goes straight on with nothing
 * unsaved. The app stops its jobs only once the window is really gone, so Cancel leaves a running
 * job running. */
export function UnsavedClose() {
  const [asking, setAsking] = useState<Unsaved[] | null>(null)
  const [action, setAction] = useState<Action>(null)
  const [failed, setFailed] = useState<string | null>(null)
  // The close listener is registered once, so it reads these through refs: another close while a
  // save or the close itself is going must change nothing, and one while the question is up keeps
  // a failed save's message in view.
  const acting = useRef<Action>(null)
  const open = useRef(false)
  const act = (next: Action) => {
    acting.current = next
    setAction(next)
  }
  const ask = (unsaved: Unsaved[] | null) => {
    open.current = unsaved !== null
    setAsking(unsaved)
  }

  useEffect(() => {
    let disposed = false
    let unlisten: (() => void) | undefined
    void getCurrentWindow()
      .onCloseRequested((event) => {
        if (acting.current) {
          event.preventDefault()
          return
        }
        const unsaved = unsavedDrafts()
        if (unsaved.length === 0) return
        event.preventDefault()
        if (!open.current) setFailed(null)
        ask(unsaved)
      })
      .then((stop) => {
        if (disposed) void Promise.resolve(stop()).catch(() => undefined)
        else unlisten = stop
      })
      .catch(() => undefined)
    return () => {
      disposed = true
      if (unlisten) void Promise.resolve(unlisten()).catch(() => undefined)
    }
  }, [])

  const close = async () => {
    act('closing')
    try {
      await getCurrentWindow().destroy()
    } catch (error) {
      setFailed(error instanceof Error ? error.message : String(error))
      act(null)
    }
  }

  const saveAll = async () => {
    act('saving')
    setFailed(null)
    const failure = await saveAllDrafts()
    if (failure === null) return close()
    // What saved is off the list; what didn't stays, as typed.
    ask(unsavedDrafts())
    setFailed(failure)
    act(null)
  }

  return (
    <AlertDialog
      open={asking !== null}
      onOpenChange={(next) => {
        if (!next && !action) ask(null)
      }}
    >
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogMedia className='bg-amber-500/10 text-amber-600 dark:text-amber-400'>
            <CircleAlert className='size-5' />
          </AlertDialogMedia>
          <AlertDialogTitle>Save your changes before closing?</AlertDialogTitle>
          <AlertDialogDescription>These aren&apos;t saved yet:</AlertDialogDescription>
        </AlertDialogHeader>
        <ul className='grid gap-0.5 text-[12px]' aria-label='Unsaved changes'>
          {asking?.map((entry) => (
            <li key={entry.key} className='flex min-w-0 gap-2' title={entry.where}>
              <span className='shrink-0 font-medium'>{entry.editor}</span>
              <span className='truncate text-muted-foreground'>{entry.where}</span>
            </li>
          ))}
        </ul>
        {failed && (
          <p className='text-[11px] leading-5 text-destructive' role='alert'>
            Not closed: {failed}
          </p>
        )}
        <AlertDialogFooter>
          <Button variant='outline' disabled={action !== null} onClick={() => ask(null)}>
            Cancel
          </Button>
          <Button variant='outline' disabled={action !== null} onClick={() => void close()}>
            Don&apos;t save
          </Button>
          <Button disabled={action !== null} onClick={() => void saveAll()}>
            {action === 'saving' ? 'Saving…' : 'Save all'}
          </Button>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}

/** The dot on an editor's tab, or on the SFX glossary's entry, while it has unsaved changes. */
export function UnsavedDot({ draft }: { draft: string }) {
  if (!useUnsaved(draft)) return null
  return (
    <span
      role='img'
      aria-label='Unsaved changes'
      title='Unsaved changes'
      className='size-1.5 shrink-0 rounded-full bg-primary'
    />
  )
}
