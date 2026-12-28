// The reader's pairing and turning, apart from its component so they're tested on their own.
// From upstream koharu-rs/koharu@1cc47386 (packages/koharu/components/editor/Reader.tsx).

import type { CssFrame } from '@/lib/geometry'
import type { CanvasSide } from '@koharu/bridge/canvas'
import type { Block } from '@koharu/bridge/protocol'

/** The way pages turn: right to left, as Japanese manga reads, or left to right. */
export type Turning = 'rtl' | 'ltr'

/** A spread: the indexes of the pages it shows side by side, in reading order. */
export type Spread = number[]

/** The chapter's `count` pages as a book's spreads: the first page alone when it stands alone, as a
 * cover does, then two at a time. */
export function spreads(count: number, firstAlone: boolean): Spread[] {
  const paired: Spread[] = firstAlone && count > 0 ? [[0]] : []
  for (let index = paired.length; index < count; index += 2) {
    paired.push(index + 1 < count ? [index, index + 1] : [index])
  }
  return paired
}

/** The chapter's `count` pages one at a time, as a narrow window shows them. */
export function singles(count: number): Spread[] {
  return Array.from({ length: count }, (_, index) => [index])
}

/** Where a turn by `by` from the spread at `at` lands, kept within the chapter; null when it stays
 * where it is, at either end. From no spread (`at` is -1), forward goes to the first and back to
 * the last. Upstream's turn past either end shows nothing new; this says so instead. */
export function turned(count: number, at: number, by: number): number | null {
  if (count === 0) return null
  const next = at < 0 ? (by > 0 ? 0 : count - 1) : Math.min(Math.max(at + by, 0), count - 1)
  return next === at ? null : next
}

/** What a key does in the reader: a turn forward (1) or back (-1), the first or the last spread,
 * or nothing. The arrows across follow the direction; ↓, Page Down and Space always go forward,
 * ↑ and Page Up back. `key` is a `KeyboardEvent.key`. */
export function keyTurn(key: string, direction: Turning): 1 | -1 | 'first' | 'last' | null {
  switch (key) {
    case 'ArrowLeft':
      return direction === 'rtl' ? 1 : -1
    case 'ArrowRight':
      return direction === 'rtl' ? -1 : 1
    case 'ArrowDown':
    case 'PageDown':
    case ' ':
      return 1
    case 'ArrowUp':
    case 'PageUp':
      return -1
    case 'Home':
      return 'first'
    case 'End':
      return 'last'
    default:
      return null
  }
}

/** What a click on the left half and on the right half turns by: right to left, the left half
 * goes forward. */
export function halfTurns(direction: Turning): [left: 1 | -1, right: 1 | -1] {
  return direction === 'rtl' ? [1, -1] : [-1, 1]
}

/** The side a spread's later page takes beside its first, the canvas's own: on its left as
 * Japanese manga reads. */
export function facingSide(direction: Turning): CanvasSide {
  return direction === 'rtl' ? 'left' : 'right'
}

/** A spread's size in pixels, both pages side by side and the taller one's height, as
 * koharu-canvas lays them out (`spread` in its spread.rs). */
export function spreadSize(
  page: { width: number; height: number },
  facing: { width: number; height: number } | null,
): [number, number] {
  if (!facing) return [page.width, page.height]
  return [page.width + facing.width, Math.max(page.height, facing.height)]
}

/** The top left corners of a spread's page and of the page facing it, in the spread's pixels, as
 * koharu-canvas places them (`spread` in its spread.rs). */
export function spreadPlaces(
  page: { width: number; height: number },
  facing: { width: number; height: number } | null,
  side: CanvasSide,
): [page: [number, number], facing: [number, number]] {
  const height = Math.max(page.height, facing?.height ?? 0)
  const facingTop = facing ? (height - facing.height) / 2 : 0
  return [
    [facing && side === 'left' ? facing.width : 0, (height - page.height) / 2],
    [side === 'left' ? 0 : page.width, facingTop],
  ]
}

/** A text block and where its box shows in the reader, in CSS pixels. */
export interface PlacedBlock {
  block: Block
  frame: CssFrame
}

/** How far outside a block's box a right-click still means it, in CSS pixels: a bubble reaches
 * past its text. */
const reach = 16

/** The block a right-click at `x`, `y` means: the smallest box it's in, or else the nearest one
 * within reach. */
export function blockAt(blocks: PlacedBlock[], x: number, y: number): PlacedBlock | null {
  let best: { placed: PlacedBlock; away: number; size: number } | null = null
  for (const placed of blocks) {
    const { left, top, width, height } = placed.frame
    const away = Math.hypot(
      Math.max(left - x, 0, x - left - width),
      Math.max(top - y, 0, y - top - height),
    )
    const size = width * height
    if (away > reach) continue
    if (!best || away < best.away || (away === best.away && size < best.size))
      best = { placed, away, size }
  }
  return best?.placed ?? null
}

/** The page indicator's place: the spread's pages, such as 4–5, of the chapter's `count`. */
export function spreadLabel(spread: Spread | undefined, count: number): string {
  const [first, second] = spread ?? []
  const shown =
    first === undefined ? '–' : second === undefined ? `${first + 1}` : `${first + 1}–${second + 1}`
  return `${shown} / ${count}`
}
