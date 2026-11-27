'use client'

import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'

import { call } from '@/lib/backend'
import { pageKey, projectKey, refresh, useProject } from '@/lib/queries'
import { commands, type BlockFont, type SeriesFonts, type TagFont } from '@koharu/bridge/protocol'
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
import { cn } from '@koharu/ui/lib/utils'

import { goToPage } from './api'
import { fontDetail, sameFont, tagLabel } from './fonts'
import { typeColor } from './tags'

/** Applying the series' fonts to the open chapter, which says what changes and asks first: each
 * tag's font now and after, and the blocks set by hand, which keep their font unless ticked. */
export function ApplyFontsDialog({
  series,
  open,
  onOpenChange,
}: {
  series: SeriesFonts
  open: boolean
  onOpenChange: (open: boolean) => void
}) {
  const project = useProject().data
  const preview = useQuery({
    queryKey: ['cfmt-apply-fonts', project?.name ?? null, project?.revision ?? null],
    queryFn: () => call(commands.previewSeriesFonts),
    enabled: open && Boolean(project),
    // Read afresh at every opening: the series' fonts can change while the chapter's revision
    // stays the same (closed, the fonts changed, opened again).
    gcTime: 0,
  })
  const [handSetToo, setHandSetToo] = useState(false)
  const [busy, setBusy] = useState(false)
  const data = preview.isFetching ? undefined : preview.data
  const handSet = data?.hand_set ?? []
  const changes = (data?.changes ?? 0) + (handSetToo ? handSet.length : 0)

  const apply = async () => {
    setBusy(true)
    try {
      await call(commands.applySeriesFonts, handSetToo)
      await refresh(projectKey, pageKey)
      onOpenChange(false)
    } catch {
      // The error toast says why; the chapter is as it was.
    } finally {
      setBusy(false)
    }
  }

  const selectHandSet = () => {
    const first = handSet[0]
    if (!first) return
    onOpenChange(false)
    goToPage(
      first.page,
      handSet.filter((block) => block.page === first.page).map((block) => block.layer),
    )
  }

  return (
    <Dialog open={open} onOpenChange={(next) => !busy && onOpenChange(next)}>
      <DialogContent className='grid-cols-1 gap-3 p-5 sm:max-w-xl' data-testid='apply-fonts'>
        <DialogHeader>
          <DialogTitle className='text-[15px]'>
            Letter {series.chapter} in the series&apos; fonts?
          </DialogTitle>
          <DialogDescription className='text-[11px] leading-5'>
            Each block takes its tag&apos;s font from {series.title}. Lines may break differently
            and boxes may overflow, so the overflow check runs again on every page. One undo step.
          </DialogDescription>
        </DialogHeader>

        {!data ? (
          <p className='text-[11px] text-muted-foreground'>
            {preview.isError
              ? "What changes didn't read. The error says why."
              : 'Reading the chapter…'}
          </p>
        ) : (
          <>
            <div className='overflow-hidden rounded-lg border border-border/70 text-[11px]'>
              <div className='grid grid-cols-[6.5rem_minmax(0,1fr)_1rem_minmax(0,1.2fr)_4.5rem] gap-2 bg-foreground/[0.03] px-3 py-1.5 text-[9px] font-medium tracking-[0.06em] text-muted-foreground uppercase'>
                <span>Tag</span>
                <span>Now</span>
                <span />
                <span>Becomes</span>
                <span className='text-right'>Change</span>
              </div>
              {[...data.rows]
                .sort(
                  (left, right) =>
                    Number(right.changes > 0) - Number(left.changes > 0) ||
                    Number(right.blocks > 0) - Number(left.blocks > 0),
                )
                .map((row) => {
                  const same = row.changes === 0
                  return (
                    <div
                      key={row.block_type}
                      className={cn(
                        'grid grid-cols-[6.5rem_minmax(0,1fr)_1rem_minmax(0,1.2fr)_4.5rem] items-center gap-2 border-t border-border/40 px-3 py-1.5',
                        same && 'opacity-50',
                      )}
                    >
                      <span className='flex items-center gap-1.5'>
                        <span
                          className='size-2 shrink-0 rounded-full'
                          style={{ background: typeColor(row.block_type) }}
                        />
                        {tagLabel(row.block_type)}
                      </span>
                      {row.blocks ? (
                        <FontName font={row.now} />
                      ) : (
                        <span className='text-muted-foreground'>—</span>
                      )}
                      <span className='text-muted-foreground'>
                        {sameFont(row.now, row.after) ? '=' : '→'}
                      </span>
                      <FontName font={row.after} />
                      <span className='text-right tabular-nums'>
                        {row.blocks === 0 ? 'no blocks' : same ? 'same' : row.changes}
                      </span>
                    </div>
                  )
                })}
            </div>

            {handSet.length > 0 && (
              <div className='grid gap-1.5 rounded-lg border border-amber-500/30 bg-amber-500/[0.06] p-3 text-[11px]'>
                <div className='flex items-baseline justify-between gap-2'>
                  <span className='font-medium'>
                    {handSet.length === 1
                      ? '1 block has a font set by hand'
                      : `${handSet.length} blocks have a font set by hand`}
                  </span>
                  <button
                    type='button'
                    className='text-[11px] text-primary hover:underline'
                    onClick={selectHandSet}
                  >
                    Close this and select them
                  </button>
                </div>
                <ul className='grid max-h-28 gap-0.5 overflow-y-auto text-muted-foreground'>
                  {groupHandSet(handSet).map((group) => (
                    <li key={group.key}>
                      p. {group.page} · {tagLabel(group.type)}
                      {group.count > 1 && ` ×${group.count}`} ·{' '}
                      <span className='text-foreground'>{group.font}</span>
                    </li>
                  ))}
                </ul>
                <label className='flex items-center gap-2'>
                  <Checkbox
                    checked={handSetToo}
                    onCheckedChange={(on) => setHandSetToo(on === true)}
                  />
                  Put these on their tag&apos;s font too
                </label>
                {!handSetToo && (
                  <span className='text-[10px] text-muted-foreground'>
                    Left unticked, they keep their own fonts.
                  </span>
                )}
              </div>
            )}
          </>
        )}

        <DialogFooter className='items-center sm:justify-between'>
          <span className='text-[11px] text-muted-foreground'>
            {data && `${changes} ${changes === 1 ? 'block changes' : 'blocks change'} font.`}
          </span>
          <span className='flex gap-2'>
            <Button variant='outline' disabled={busy} onClick={() => onOpenChange(false)}>
              Cancel
            </Button>
            <Button disabled={!data || busy} onClick={() => void apply()}>
              {changes > 0
                ? `Apply to ${changes} ${changes === 1 ? 'block' : 'blocks'}`
                : "Take the series' fonts"}
            </Button>
          </span>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

function FontName({ font }: { font: TagFont | null }) {
  if (!font) return <span className='text-muted-foreground'>Settings&apos; fonts</span>
  const detail = fontDetail(font)
  return (
    <span className='truncate'>
      {font.font}
      {detail && <span className='text-muted-foreground'> {detail}</span>}
    </span>
  )
}

/** The hand-set blocks by page, tag and font, in reading order. */
function groupHandSet(blocks: BlockFont[]) {
  const groups: {
    key: string
    page: number
    type: BlockFont['block_type']
    font: string
    count: number
  }[] = []
  for (const block of blocks) {
    const font = block.own
      ? `${block.own.font}${fontDetail(block.own) ? ` ${fontDetail(block.own)}` : ''}`
      : "Settings' fonts"
    const key = `${block.page_number}:${block.block_type}:${font}`
    const group = groups.find((entry) => entry.key === key)
    if (group) group.count += 1
    else groups.push({ key, page: block.page_number, type: block.block_type, font, count: 1 })
  }
  return groups
}
