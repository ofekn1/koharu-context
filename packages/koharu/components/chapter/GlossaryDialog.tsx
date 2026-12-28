'use client'

import { useCallback, useRef } from 'react'
import { create } from 'zustand'

import { Dialog, DialogContent, DialogHeader, DialogTitle } from '@koharu/ui/components/dialog'
import { Spinner } from '@koharu/ui/components/spinner'

import { useSeries } from '../series/api'
import { CastEditor, type Adding } from '../series/CastEditor'
import { refreshGlossary } from './send'

type GlossaryRequest = { adding: Adding | null }

// The request is kept here, not in the Chapter tab, so Properties' tags form opens the same dialog.
const useGlossaryRequest = create<{ request: GlossaryRequest | null }>(() => ({ request: null }))

/** Opens Characters & Terms, on a new character or term when `adding` names one. */
export function openGlossary(adding: Adding | null = null): void {
  useGlossaryRequest.setState({ request: { adding } })
}

/** The series home's Characters & Terms, on the open chapter's series, in a wide dialog. A
 * save goes through the same command, so Send and the tag fields read it again at once. */
export function GlossaryDialog({ series, title }: { series: string; title: string }) {
  const request = useGlossaryRequest((state) => state.request)
  const overview = useSeries(request ? series : null).data
  const dirty = useRef(false)
  const onDirty = useCallback((value: boolean) => {
    dirty.current = value
  }, [])

  return (
    <Dialog
      open={request !== null}
      onOpenChange={(open) => {
        if (open) return
        if (dirty.current && !window.confirm('Close without saving the changes?')) return
        dirty.current = false
        useGlossaryRequest.setState({ request: null })
      }}
    >
      {/* The editor's sticky footer takes the dialog's surface rather than the page's. */}
      <DialogContent className='max-h-[88vh] grid-cols-1 overflow-y-auto pb-0 [--surface-canvas:var(--popover)] sm:max-w-[min(1120px,calc(100%-2rem))]'>
        <DialogHeader>
          <DialogTitle>Characters &amp; Terms · {title}</DialogTitle>
        </DialogHeader>
        {overview ? (
          <CastEditor
            overview={overview}
            adding={request?.adding}
            onSaved={refreshGlossary}
            onDirty={onDirty}
          />
        ) : (
          <div className='flex justify-center py-10'>
            <Spinner className='size-4' />
          </div>
        )}
      </DialogContent>
    </Dialog>
  )
}
