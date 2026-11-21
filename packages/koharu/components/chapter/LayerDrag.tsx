'use client'

import { type PointerEvent, type RefObject, useEffect, useRef, useState } from 'react'

import { isLockedLayer } from '@/lib/document'
import type { EntityId, Layer } from '@koharu/bridge/protocol'

// How far a press on a row moves before it's a drag, so a click still selects.
const THRESHOLD = 4
// Within this many pixels of the list's top or bottom, a drag scrolls it, faster nearer the edge.
const EDGE = 28
const SPEED = 12

type Row = { layer: Layer; depth: number }

export type LayerDrag = {
  /** The list's content: the rows, found by `data-layer-row`, and the drop line. */
  list: RefObject<HTMLDivElement | null>
  /** The layer being dragged, once the press has moved far enough. */
  dragging: EntityId | null
  /** Where the drop line is, from the list's top, while a drop would move the layer. */
  line: number | null
  /** On a row's pointer down: `rows` are the list's rows as shown, and `onMove` the arrows' move. */
  start: (event: PointerEvent, drag: Start) => void
}

type Start = {
  layer: Layer
  rows: Row[]
  page: EntityId
  onMove: (delta: number) => void
}

/** Dragging a layer row to a new place among its siblings in Properties, after upstream's
 * open PR koharu-rs/koharu#959 ("drag-and-drop reordering of layers"): the drag, a drop line and
 * scrolling near the list's edge. A drop goes through `onMove`, the arrows' own move, so there's
 * one way to reorder. Unlike #959 a drop never changes a layer's parent, as the arrows never do,
 * and it needs no drag library. Within a page's text group the order is the reading order the
 * Chapter tab and Send use, so dragging a text block reorders its lines. */
export function useLayerDrag(): LayerDrag {
  const list = useRef<HTMLDivElement>(null)
  const [dragging, setDragging] = useState<EntityId | null>(null)
  const [line, setLine] = useState<number | null>(null)
  const stop = useRef<(() => void) | null>(null)

  useEffect(() => () => stop.current?.(), [])

  const start = (event: PointerEvent, { layer, rows, page, onMove }: Start) => {
    if (event.button !== 0 || isLockedLayer(layer)) return
    stop.current?.()
    const parent = layer.parent ?? page
    // The arrows' siblings, in the order shown.
    const siblings = rows.filter(
      (row) => (row.layer.parent ?? page) === parent && !isLockedLayer(row.layer),
    )
    const source = siblings.findIndex((row) => row.layer.id === layer.id)
    const last = siblings.at(-1)
    if (source < 0 || !last) return
    // The last row under the last sibling, where a drop at the end draws its line.
    let end = rows.indexOf(last)
    while (rows[end + 1] && rows[end + 1]!.depth > last.depth) end++
    const endRow = rows[end]!.layer.id

    const pointer = event.pointerId
    const startY = event.clientY
    let y = startY
    let moving = false
    let cancelled = false
    let delta = 0
    let frame = 0

    const row = (id: EntityId) =>
      list.current?.querySelector<HTMLElement>(`[data-layer-row="${CSS.escape(id)}"]`)

    const place = () => {
      const content = list.current
      if (!content || cancelled) return
      const rects = siblings.map((sibling) => row(sibling.layer.id)?.getBoundingClientRect())
      let slot = rects.findIndex((rect) => rect && y < rect.top + rect.height / 2)
      if (slot < 0) slot = siblings.length
      delta = (slot > source ? slot - 1 : slot) - source
      const at =
        slot < siblings.length ? rects[slot]?.top : row(endRow)?.getBoundingClientRect().bottom
      setLine(delta && at !== undefined ? at - content.getBoundingClientRect().top : null)
    }

    const scroll = () => {
      frame = 0
      const viewport = list.current?.closest<HTMLElement>('[data-slot="scroll-area-viewport"]')
      if (!moving || cancelled || !viewport) return
      const bounds = viewport.getBoundingClientRect()
      const up = bounds.top + EDGE - y
      const down = y - (bounds.bottom - EDGE)
      const speed = up > 0 ? -Math.min(up, EDGE) : down > 0 ? Math.min(down, EDGE) : 0
      if (!speed) return
      viewport.scrollTop += (speed / EDGE) * SPEED
      place()
      frame = requestAnimationFrame(scroll)
    }

    const move = (next: globalThis.PointerEvent) => {
      if (next.pointerId !== pointer) return
      y = next.clientY
      if (!moving) {
        if (Math.abs(y - startY) < THRESHOLD) return
        moving = true
        setDragging(layer.id)
        document.body.style.cursor = 'grabbing'
      }
      place()
      if (!frame) frame = requestAnimationFrame(scroll)
    }

    const finish = (next: globalThis.PointerEvent, drop: boolean) => {
      if (next.pointerId !== pointer) return
      const moved = moving
      const by = cancelled ? 0 : delta
      stop.current?.()
      if (!moved) return
      // The press was a drag, so the click it ends with doesn't select the row.
      const swallow = (click: MouseEvent) => {
        click.preventDefault()
        click.stopPropagation()
      }
      window.addEventListener('click', swallow, { capture: true, once: true })
      window.setTimeout(() => window.removeEventListener('click', swallow, { capture: true }), 0)
      if (drop && by) onMove(by)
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

  return { list, dragging, line, start }
}

/** Where a drop would put the dragged layer. */
export function DropLine({ top }: { top: number | null }) {
  if (top === null) return null
  return (
    <div
      aria-hidden
      className='pointer-events-none absolute inset-x-1 z-20 h-0.5 -translate-y-1/2 rounded-full bg-primary'
      style={{ top }}
    />
  )
}
