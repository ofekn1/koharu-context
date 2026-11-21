'use client'

import type { VirtualItem } from '@tanstack/react-virtual'
import { type PointerEvent, type RefObject, useEffect, useRef, useState } from 'react'

import type { EntityId } from '@koharu/bridge/protocol'

// As the layer drag's (LayerDrag.tsx): a press moves this far before it's a drag, so a click still
// selects, and near the list's edge a drag scrolls it, faster nearer the edge.
const THRESHOLD = 4
const EDGE = 28
const SPEED = 12

/** Where a drop at `y` (from the list content's top) puts the page at `source`: `target` is its
 * place among the other pages, as `move_page` takes it, and `line` where the drop line goes, or
 * null when the drop would leave the page where it is. `rows` are every page's row, on screen or
 * not, as the virtualizer measures them. */
export function dropPlace(
  rows: Pick<VirtualItem, 'start' | 'size' | 'end'>[],
  y: number,
  source: number,
): { target: number; line: number | null } {
  let slot = rows.findIndex((row) => y < row.start + row.size / 2)
  if (slot < 0) slot = rows.length
  const target = slot > source ? slot - 1 : slot
  if (target === source || rows.length === 0) return { target: source, line: null }
  const line =
    slot < rows.length
      ? rows[slot - 1]
        ? (rows[slot - 1]!.end + rows[slot]!.start) / 2
        : rows[slot]!.start
      : rows.at(-1)!.end
  return { target, line }
}

export type PageDrag = {
  /** The page being dragged, once the press has moved far enough. */
  dragging: EntityId | null
  /** Where the drop line is, from the list content's top, while a drop would move the page. */
  line: number | null
  /** On a page row's pointer down, with the page's place in the chapter. */
  start: (event: PointerEvent, page: EntityId, source: number) => void
}

/** Dragging a page in the page list to a new place, as the layer drag does layers:
 * a threshold, a drop line between two pages, Escape to cancel and scrolling near the edge. The list
 * is virtualized, so the drop place comes from the virtualizer's measured rows, not the rows on
 * screen. A drop is upstream's `move_page`, one undo step. `blocked` is when no drag starts: the list
 * is filtered, so a drop would jump hidden pages, or a Run or a Send reads the page order. */
export function usePageDrag({
  content,
  viewport,
  rows,
  blocked,
  onMove,
}: {
  /** The list's content, which the rows are placed in. */
  content: RefObject<HTMLDivElement | null>
  /** The list's scrolling viewport. */
  viewport: RefObject<HTMLDivElement | null>
  /** Every page's row, measured or estimated. */
  rows: () => VirtualItem[]
  blocked: boolean
  onMove: (page: EntityId, target: number) => void
}): PageDrag {
  const [dragging, setDragging] = useState<EntityId | null>(null)
  const [line, setLine] = useState<number | null>(null)
  const stop = useRef<(() => void) | null>(null)

  useEffect(() => () => stop.current?.(), [])
  // A Run or a Send that starts mid-drag ends it.
  useEffect(() => {
    if (blocked) stop.current?.()
  }, [blocked])

  const start = (event: PointerEvent, page: EntityId, source: number) => {
    if (event.button !== 0 || blocked) return
    if ((event.target as HTMLElement).closest('button,[role="menuitem"]')) return
    stop.current?.()

    const pointer = event.pointerId
    const startY = event.clientY
    let y = startY
    let moving = false
    let cancelled = false
    let target = source
    let frame = 0

    const place = () => {
      const list = content.current
      if (!list || cancelled) return
      const found = dropPlace(rows(), y - list.getBoundingClientRect().top, source)
      target = found.target
      setLine(found.line)
    }

    const scroll = () => {
      frame = 0
      const element = viewport.current
      if (!moving || cancelled || !element) return
      const bounds = element.getBoundingClientRect()
      const up = bounds.top + EDGE - y
      const down = y - (bounds.bottom - EDGE)
      const speed = up > 0 ? -Math.min(up, EDGE) : down > 0 ? Math.min(down, EDGE) : 0
      if (!speed) return
      element.scrollTop += (speed / EDGE) * SPEED
      place()
      frame = requestAnimationFrame(scroll)
    }

    const move = (next: globalThis.PointerEvent) => {
      if (next.pointerId !== pointer) return
      y = next.clientY
      if (!moving) {
        if (Math.abs(y - startY) < THRESHOLD) return
        moving = true
        setDragging(page)
        document.body.style.cursor = 'grabbing'
      }
      place()
      if (!frame) frame = requestAnimationFrame(scroll)
    }

    const finish = (next: globalThis.PointerEvent, drop: boolean) => {
      if (next.pointerId !== pointer) return
      const moved = moving
      const to = cancelled ? source : target
      stop.current?.()
      if (!moved) return
      // The press was a drag, so the click it ends with doesn't select the page.
      const swallow = (click: MouseEvent) => {
        click.preventDefault()
        click.stopPropagation()
      }
      window.addEventListener('click', swallow, { capture: true, once: true })
      window.setTimeout(() => window.removeEventListener('click', swallow, { capture: true }), 0)
      if (drop && to !== source) onMove(page, to)
    }
    const up = (next: globalThis.PointerEvent) => finish(next, true)
    const cancel = (next: globalThis.PointerEvent) => finish(next, false)
    // Escape drops nothing; the release still ends the drag.
    const key = (next: KeyboardEvent) => {
      if (next.key !== 'Escape' || !moving || cancelled) return
      next.preventDefault()
      next.stopPropagation()
      cancelled = true
      setLine(null)
    }

    window.addEventListener('pointermove', move)
    window.addEventListener('pointerup', up)
    window.addEventListener('pointercancel', cancel)
    window.addEventListener('keydown', key, { capture: true })
    stop.current = () => {
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', up)
      window.removeEventListener('pointercancel', cancel)
      window.removeEventListener('keydown', key, { capture: true })
      cancelAnimationFrame(frame)
      document.body.style.cursor = ''
      setDragging(null)
      setLine(null)
      stop.current = null
    }
  }

  return { dragging, line, start }
}
