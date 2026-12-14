'use client'

import { useKoharuStore } from '@/lib/store'
import type { EntityId } from '@koharu/bridge/protocol'
import { cn } from '@koharu/ui/lib/utils'

import { useChapterTags, useChapterView, useHoveredLine } from './api'
import { flagged } from './tags'

/** Each block's number on the page in reading order, over the canvas while Review's switch is on,
 * and the frame of the line pointed at in Review's list. A flagged block's number carries the amber
 * `!` Review's list marks it with, so the page says which bubble a flag is about. The numbers and
 * boxes are the chapter read's, as the MCP server's `view_page` draws them for the agent, so the
 * user and the agent count the same way. The canvas is WebGPU, so they sit in the page above it and
 * follow its zoom and pan, as the editor's own overlay does. */
export function ReadingOrderOverlay({ page }: { page: EntityId }) {
  const numbers = useChapterView((state) => state.numbers)
  const hovered = useHoveredLine((state) => state.layer)
  return numbers || hovered ? <Numbers page={page} numbers={numbers} hovered={hovered} /> : null
}

// `view_page`'s red, so the two pictures look alike.
const RED = 'rgb(230 30 60)'
// The pointed-at line's frame, apart from the numbers' red.
const BLUE = 'rgb(37 99 235)'
// A flagged line's number, and its frame while pointed at: Review's list's amber, dark enough for
// white text.
const AMBER = 'rgb(217 119 6)'

function Numbers({
  page,
  numbers,
  hovered,
}: {
  page: EntityId
  numbers: boolean
  hovered: EntityId | null
}) {
  // Subscribed here, as the editor's overlay is, so a camera change re-renders the numbers alone.
  const camera = useKoharuStore((state) => state.camera)
  const blocks = useChapterTags().data?.pages.find((entry) => entry.page === page)?.blocks ?? []
  const dpr = window.devicePixelRatio
  const x = (value: number) => (value * camera.zoom + camera.translation[0]) / dpr
  const y = (value: number) => (value * camera.zoom + camera.translation[1]) / dpr
  return (
    <div
      data-testid='reading-order'
      className='pointer-events-none absolute inset-0 overflow-hidden'
      aria-hidden
    >
      {blocks.map((block, index) => {
        if (!block.area) return null
        const [left, top, right, bottom] = block.area
        const pointed = block.layer === hovered
        if (!numbers && !pointed) return null
        const flag = flagged(block)
        const marked = pointed ? (flag ? AMBER : BLUE) : RED
        return (
          <div
            key={block.layer}
            data-reading-order={numbers ? index + 1 : undefined}
            data-hovered-line={pointed || undefined}
            data-flagged={(numbers && flag) || undefined}
            className={cn(
              'absolute box-border',
              pointed ? 'rounded-[2px] border-[2.5px]' : 'rounded-[1px] border-[1.5px]',
            )}
            style={{
              left: x(left),
              top: y(top),
              width: x(right) - x(left),
              height: y(bottom) - y(top),
              borderColor: marked,
              backgroundColor: pointed
                ? `color-mix(in srgb, ${marked} 12%, transparent)`
                : undefined,
            }}
          >
            {numbers && (
              <span
                className='absolute bottom-full left-[-1.5px] min-w-4 rounded-t-[3px] px-1 text-center text-[11px] leading-4 font-semibold whitespace-nowrap text-white tabular-nums'
                style={{ backgroundColor: flag ? AMBER : pointed ? BLUE : RED }}
              >
                {index + 1}
                {flag && ' !'}
              </span>
            )}
          </div>
        )
      })}
    </div>
  )
}
