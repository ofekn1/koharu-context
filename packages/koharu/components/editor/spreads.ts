// The reader's pairing and turning, apart from its component so they're tested on their own.
// From upstream koharu-rs/koharu@1cc47386 (packages/koharu/components/editor/Reader.tsx).

import type { CanvasSide } from '@koharu/bridge/canvas'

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

/** The page indicator's place: the spread's pages, such as 4–5, of the chapter's `count`. */
export function spreadLabel(spread: Spread | undefined, count: number): string {
  const [first, second] = spread ?? []
  const shown =
    first === undefined ? '–' : second === undefined ? `${first + 1}` : `${first + 1}–${second + 1}`
  return `${shown} / ${count}`
}
