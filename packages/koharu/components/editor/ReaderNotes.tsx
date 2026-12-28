'use client'

import { Flag } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { clearFlag, leaveNote } from '@/components/chapter/api'
import type { PlacedBlock } from '@/components/editor/spreads'
import type { EntityId, LineFlag } from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import { HoverCard, HoverCardContent, HoverCardTrigger } from '@koharu/ui/components/hover-card'
import { Popover, PopoverContent } from '@koharu/ui/components/popover'
import { Textarea } from '@koharu/ui/components/textarea'

interface ReaderNotesProps {
  /** The text blocks on the pages shown, where they show. */
  blocks: PlacedBlock[]
  /** The block whose note is open. */
  noting: EntityId | null
  onNote: (layer: EntityId | null) => void
}

/** The user's notes in Read mode: a flag at the corner of each noted block, whose note shows on
 * hover, and the box a note is typed in. A note is a flag of the check Reader on its block, so
 * Review lists it with the others. */
export function ReaderNotes({ blocks, noting, onNote }: ReaderNotesProps) {
  const { t } = useTranslation()
  const open = blocks.find(({ block }) => block.layer === noting)
  return (
    <div className='pointer-events-none absolute inset-0 overflow-hidden'>
      {blocks.map(({ block, frame }) => {
        const note = readerNote(block.line_flags)
        // Its card would stay open beside the box, the pointer still on it.
        if (!note || block.layer === noting) return null
        return (
          <HoverCard key={block.layer}>
            <HoverCardTrigger
              delay={150}
              render={
                <button
                  type='button'
                  aria-label={t('reader.noteOn', { note: note.note })}
                  className='pointer-events-auto absolute flex size-5 -translate-x-1/2 -translate-y-1/2 items-center justify-center rounded-full border border-orange-300 bg-orange-100 text-orange-800 shadow-sm outline-none focus-visible:ring-2 focus-visible:ring-ring'
                  style={{ left: frame.left + frame.width, top: frame.top }}
                  onClick={() => onNote(block.layer)}
                  onContextMenu={(event) => {
                    event.preventDefault()
                    onNote(block.layer)
                  }}
                />
              }
            >
              <Flag className='size-2.5' />
            </HoverCardTrigger>
            <HoverCardContent side='right' align='start' className='grid gap-2'>
              <p className='text-xs leading-4.5 break-words whitespace-pre-wrap'>{note.note}</p>
              <div className='flex justify-between gap-2'>
                <Button
                  size='sm'
                  variant='outline'
                  className='h-7 text-xs'
                  onClick={() => void clearFlag(block.layer, note).catch(() => undefined)}
                >
                  {t('reader.clearNote')}
                </Button>
                <Button
                  size='sm'
                  variant='outline'
                  className='h-7 text-xs'
                  onClick={() => onNote(block.layer)}
                >
                  {t('reader.editNote')}
                </Button>
              </div>
            </HoverCardContent>
          </HoverCard>
        )
      })}
      {open && (
        <NoteBox
          key={open.block.layer}
          placed={open}
          note={readerNote(open.block.line_flags)?.note ?? ''}
          onClose={() => onNote(null)}
        />
      )}
    </div>
  )
}

function NoteBox({
  placed: { block, frame },
  note,
  onClose,
}: {
  placed: PlacedBlock
  note: string
  onClose: () => void
}) {
  const { t } = useTranslation()
  const outline = useRef<HTMLDivElement>(null)
  const field = useRef<HTMLTextAreaElement>(null)
  const [draft, setDraft] = useState(note)
  // What was typed and isn't saved or being saved: a click beside the box saves it, and so does a
  // turned page or going back to Edit, which takes the box away. Null with nothing to save.
  const unsaved = useRef<string | null>(null)
  const [saving, setSaving] = useState(false)
  const open = useRef(false)
  const { layer } = block
  useEffect(() => {
    open.current = true
    return () => {
      open.current = false
      if (unsaved.current?.trim()) void leaveNote(layer, unsaved.current).catch(() => undefined)
      unsaved.current = null
    }
  }, [layer])
  const save = async () => {
    if (saving) return
    setSaving(true)
    unsaved.current = null
    try {
      await leaveNote(layer, draft)
      // Closed another way meanwhile, another line's box may be the one open.
      if (open.current) onClose()
    } catch {
      if (!open.current) return
      // The error toast says why; what was typed stays in the box.
      unsaved.current = draft
      setSaving(false)
      field.current?.focus()
    }
  }
  return (
    <>
      {/* Over the page's halves, so the click that closes the box doesn't also turn the page. */}
      <div
        data-testid='reader-note-backdrop'
        className='pointer-events-auto absolute inset-0'
        onContextMenu={(event) => event.preventDefault()}
      />
      <div
        ref={outline}
        className='absolute rounded-md outline-2 outline-offset-2 outline-primary'
        style={{ left: frame.left, top: frame.top, width: frame.width, height: frame.height }}
      />
      <Popover
        open
        onOpenChange={(open, details) => {
          if (open) return
          if (details.reason === 'escape-key') unsaved.current = null
          // The save closes the box once it's done, so a failed one keeps the words.
          else if (saving) return
          if (unsaved.current?.trim()) void save()
          else onClose()
        }}
      >
        <PopoverContent
          anchor={outline}
          side='right'
          align='start'
          sideOffset={12}
          initialFocus={field}
          aria-label={t('reader.note')}
        >
          <label className='grid gap-1.5 text-xs font-medium'>
            {t('reader.note')}
            <Textarea
              ref={field}
              value={draft}
              maxLength={2000}
              readOnly={saving}
              placeholder={t('reader.notePlaceholder')}
              className='max-h-48 font-normal'
              onChange={(event) => {
                setDraft(event.target.value)
                unsaved.current = event.target.value
              }}
              onKeyDown={(event) => {
                if (event.key !== 'Enter' || event.shiftKey || event.nativeEvent.isComposing) return
                event.preventDefault()
                void save()
              }}
            />
          </label>
          <div className='flex items-center justify-between gap-2'>
            <span className='text-[11px] text-muted-foreground'>{t('reader.noteKeys')}</span>
            <Button size='sm' className='h-7 text-xs' disabled={saving} onClick={() => void save()}>
              {t('reader.saveNote')}
            </Button>
          </div>
        </PopoverContent>
      </Popover>
    </>
  )
}

function readerNote(flags: LineFlag[]): LineFlag | undefined {
  return flags.find((flag) => flag.check === 'reader')
}
