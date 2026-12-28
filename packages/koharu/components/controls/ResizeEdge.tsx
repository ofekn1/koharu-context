import { flushSync } from 'react-dom'

import { ContextMenu, ContextMenuTrigger } from '@koharu/ui/components/context-menu'
import { cn } from '@koharu/ui/lib/utils'

import { saveSizes, setSize, useSizes } from './sizes'

const STEP = 10
/** How near its default size a drag stops at it. */
const CATCH = 8

/** An edge that sizes the element it's in, by a drag or the arrow keys, and shows only under the
 * pointer or the keyboard. It starts from the element's size on screen, so an element held smaller
 * by its window follows the pointer at once. A drag catches at the element's default size, where
 * the line changes color, unless Alt is held or the window has no room for that size. */
export function ResizeEdge({
  part,
  label,
  edge = 'right',
  initial,
  min,
  max,
  fold,
  onFit,
  menu,
}: {
  part: string
  label: string
  /** The element's side this is on. */
  edge?: 'left' | 'right' | 'bottom'
  /** The element's size until it's dragged. */
  initial: number
  min: number
  max: number
  /** The size a drag well under `min` folds the element to. */
  fold?: number
  /** Fits the element to what's in it, on a double-click or Enter. Without it, they put the element
   * back to its default size. */
  onFit?: () => void
  /** The items of the menu a right-click opens. */
  menu?: React.ReactNode
}) {
  const own = useSizes((sizes) => sizes[part])
  const down = edge === 'bottom'
  const way = edge === 'left' ? -1 : 1
  // Whole pixels, as sizes are kept: at some scalings the screen's are a fraction off.
  const measured = (element: HTMLElement) => {
    const box = element.parentElement!.getBoundingClientRect()
    return Math.round(down ? box.height : box.width)
  }
  const size = (to: number | null) => flushSync(() => setSize(part, to))
  const within = (to: number) =>
    fold !== undefined && to < (fold + min) / 2 ? fold : Math.min(max, Math.max(min, to))
  const fit = () => {
    if (onFit) onFit()
    else setSize(part, null)
    saveSizes()
  }
  // A window can hold the element smaller than `max`. What's kept is the size it stopped at, so it
  // doesn't jump out once the window is wider.
  const keep = (element: HTMLElement) => {
    const shown = measured(element)
    if (shown < (useSizes.getState()[part] ?? 0)) setSize(part, shown)
    saveSizes()
  }
  const line = (
    <div
      role='separator'
      tabIndex={0}
      aria-label={label}
      aria-orientation={down ? 'horizontal' : 'vertical'}
      aria-valuemin={fold ?? min}
      aria-valuemax={Math.round(max)}
      aria-valuenow={Math.round(Math.min(max, own ?? initial))}
      className={cn(
        'absolute z-20 touch-none outline-none after:absolute after:bg-primary after:opacity-0 hover:after:opacity-100 focus-visible:after:opacity-100 active:after:opacity-100',
        down
          ? 'inset-x-0 -bottom-1 h-2 cursor-row-resize after:inset-x-0 after:top-[3px] after:h-0.5'
          : 'inset-y-0 w-2 cursor-col-resize after:inset-y-0 after:left-[3px] after:w-0.5',
        edge === 'left' && '-left-1',
        edge === 'right' && '-right-1',
        own === undefined && 'active:after:bg-foreground',
      )}
      onPointerDown={(event) => {
        if (event.button !== 0) return
        // No text is selected along the way.
        event.preventDefault()
        const handle = event.currentTarget
        const at = (moved: { clientX: number; clientY: number }) =>
          down ? moved.clientY : moved.clientX
        const from = at(event)
        const start = measured(handle)
        handle.setPointerCapture(event.pointerId)
        let dragged = false
        const move = (moved: PointerEvent) => {
          if (at(moved) === from && !dragged) return
          dragged = true
          const to = start + (at(moved) - from) * way
          const caught = !moved.altKey && initial <= max && Math.abs(to - initial) <= CATCH
          size(caught ? null : within(to))
        }
        const end = () => {
          handle.removeEventListener('pointermove', move)
          handle.removeEventListener('lostpointercapture', end)
          if (dragged) keep(handle)
        }
        handle.addEventListener('pointermove', move)
        // Also how a cancelled drag ends.
        handle.addEventListener('lostpointercapture', end)
      }}
      onDoubleClick={fit}
      onKeyDown={(event) => {
        if (event.altKey || event.ctrlKey || event.metaKey) return
        const keys = down ? ['ArrowUp', 'ArrowDown'] : ['ArrowLeft', 'ArrowRight']
        const key = keys.indexOf(event.key)
        if (key < 0 && event.key !== 'Enter') return
        // The editor's own keys leave these to the edge.
        event.preventDefault()
        event.stopPropagation()
        if (key < 0) return fit()
        const from = measured(event.currentTarget)
        const step = (key ? STEP : -STEP) * way
        // One step folds an element at its least, and one opens it again.
        if (fold !== undefined && step < 0 && from <= min) size(fold)
        else if (fold !== undefined && step > 0 && from < min) size(min)
        else size(within(from + step))
        keep(event.currentTarget)
      }}
    />
  )
  if (!menu) return line
  return (
    <ContextMenu>
      <ContextMenuTrigger render={line} />
      {menu}
    </ContextMenu>
  )
}
