'use client'

import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'

import { FontPicker } from '@/components/controls/FontPicker'
import { call } from '@/lib/backend'
import { pageKey, projectKey, refresh, useProject } from '@/lib/queries'
import { commands, type FontFamily } from '@koharu/bridge/protocol'
import { Checkbox } from '@koharu/ui/components/checkbox'

/** The chapter's font in one step: the Inspector's Type section with no block
 * selected. A pick goes on every text block of every page as one undo step, leaving blocks on
 * another font than the chapter's when the box is ticked. */
export function ChapterFont({
  families,
  fallback,
}: {
  families: FontFamily[]
  /** What the Inspector shows for a block with no font of its own. */
  fallback: string
}) {
  const project = useProject().data
  // Keyed by the revision, as the chapter's tags are, so undo and every other edit refetch it.
  const chapter = useQuery({
    queryKey: ['cfmt-chapter-font', project?.name ?? null, project?.revision ?? null],
    queryFn: () => call(commands.getChapterFont),
    enabled: Boolean(project),
    placeholderData: (previous) => previous,
  })
  const [keepOthers, setKeepOthers] = useState(true)
  const [busy, setBusy] = useState(false)
  const others = chapter.data?.others ?? 0

  return (
    <div className='grid min-w-0 gap-1.5 p-2' data-testid='chapter-font'>
      <div className='grid min-w-0 gap-0.5'>
        <span className='text-[8px] font-medium tracking-[0.06em] text-muted-foreground uppercase'>
          Chapter font
        </span>
        <FontPicker
          value={chapter.data?.font ?? fallback}
          families={families}
          disabled={!chapter.data || busy}
          size='sm'
          ariaLabel='Chapter font'
          onChange={(font) => {
            setBusy(true)
            void call(commands.setChapterFont, font, keepOthers)
              .then(() => refresh(projectKey, pageKey))
              .catch(() => undefined)
              .finally(() => setBusy(false))
          }}
        />
      </div>
      <p className='text-[10px] leading-4 text-muted-foreground'>
        No block selected: a font picked here goes on every page, as one undo step.
      </p>
      {others > 0 && (
        <label className='flex items-start gap-1.5 text-[10px] leading-4'>
          <Checkbox
            checked={keepOthers}
            onCheckedChange={(on) => setKeepOthers(on === true)}
            className='mt-0.5'
          />
          <span>Leave the {others === 1 ? 'block' : `${others} blocks`} set to another font</span>
        </label>
      )}
    </div>
  )
}
