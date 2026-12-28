'use client'

import { ArrowLeftRight, BookOpen } from 'lucide-react'
import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type MouseEvent,
  type PointerEvent,
  type WheelEvent,
} from 'react'
import { useTranslation } from 'react-i18next'

import { FIELDS, goToPage, useChapterTags } from '@/components/chapter/api'
import { ActivityCenter } from '@/components/editor/ActivityCenter'
import { ReaderNotes } from '@/components/editor/ReaderNotes'
import { ReaderOriginal } from '@/components/editor/ReaderOriginal'
import {
  blockAt,
  facingSide,
  halfTurns,
  keyTurn,
  singles,
  spreadLabel,
  spreadPlaces,
  spreadSize,
  spreads,
  turned,
  type Turning,
} from '@/components/editor/spreads'
import { useCanvas } from '@/components/editor/useCanvas'
import { remember, remembered } from '@/components/series/api'
import { containCamera, cssFrame } from '@/lib/geometry'
import { preparedPageKey, queryClient, usePage, usePages, useProject } from '@/lib/queries'
import { receiveCanvasError, shortcutKey, useKoharuStore } from '@/lib/store'
import { prefetchCanvasPages, workspaceColor, type CanvasSide } from '@koharu/bridge/canvas'
import type { EntityId, Layer, PageSize, Point } from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import { cn } from '@koharu/ui/lib/utils'

/** How near the bottom, in pixels, the pointer brings up the page indicator. */
const indicatorReach = 80

/** The way pages turn, the viewer's own choice, remembered in this window. */
const directionKey = 'koharu.reader.direction'

/** One turn for each wheel gesture, not each of its events: this long apart, in milliseconds. */
const wheelGap = 250

/** The page shown beside the canvas's own, and the page it faces. */
interface Facing {
  with: string
  page: string
  side: CanvasSide
  size: PageSize
  layers: Layer[]
}

type Rect = [left: number, top: number, right: number, bottom: number]

/** The upright box around a shape's points, or null when it has no width or height. */
function bounds(points: Point[]): Rect | null {
  const xs = points.map((point) => point.x)
  const ys = points.map((point) => point.y)
  const box: Rect = [Math.min(...xs), Math.min(...ys), Math.max(...xs), Math.max(...ys)]
  return box[0] < box[2] && box[1] < box[3] ? box : null
}

/** The reader: the open chapter's pages fit to the window, two at a time as a book's spread while
 * the window is wider than tall, with no editing. Keys, clicks on either half, and the wheel turn
 * pages, right to left unless the viewer chooses otherwise. A right-click on a block's text leaves
 * a note on it, and holding a key shows the pages as they were imported.
 *
 * From upstream koharu-rs/koharu@1cc47386 (packages/koharu/components/editor/Reader.tsx). Upstream
 * tells its native canvas which page faces the shown one; the fork's canvas is the browser's
 * koharu-canvas, so the reader owns one, as the editor's workspace does, caches the facing page's
 * frame in it and shows it there. Upstream's per-chapter reading from a site (`gallery/readings.rs`:
 * the direction and the first page's side) is left out, so the direction is always the viewer's
 * and the cover always stands alone until Cover alone is turned off. */
export function Reader() {
  const { t } = useTranslation()
  const root = useRef<HTMLDivElement>(null)
  const surface = useRef<HTMLDivElement>(null)
  const [element, setElement] = useState<HTMLCanvasElement | null>(null)
  const canvasPage = useKoharuStore((state) => state.canvasPage)
  const canvasRevision = useKoharuStore((state) => state.canvasRevision)
  const canvasGeneration = useKoharuStore((state) => state.canvasGeneration)
  const [pageWidth, pageHeight] = useKoharuStore((state) => state.canvasSize)
  const canvasState = useCanvas(element, canvasRevision, canvasGeneration)
  const canvas = canvasState.canvas
  const project = useProject().data
  const pages = usePages().data ?? []
  const active = project?.active_page ?? null
  const index = pages.findIndex((page) => page.id === active)

  const [direction, setDirection] = useState<Turning>(() =>
    remembered(directionKey) === 'ltr' ? 'ltr' : 'rtl',
  )
  const [left, right] = halfTurns(direction)
  const side = facingSide(direction)

  // Two pages show side by side while the reader is wider than tall. The device pixel ratio is
  // part of it, so moving to another display fits again.
  const [viewport, setViewport] = useState<[number, number, number]>([0, 0, 1])
  const wide = viewport[0] > viewport[1]
  const [shifted, setShifted] = useState(false)
  const firstAlone = !shifted
  const shown = wide ? spreads(pages.length, firstAlone) : singles(pages.length)
  const at = shown.findIndex((spread) => spread.includes(index))
  const spread = shown[at]
  const first = spread && pages[spread[0]]
  const beside = spread?.[1] === undefined ? undefined : pages[spread[1]]

  // Measured from the start, not once the canvas is ready, so the pairing is right while its
  // WebGPU starts or after it fails.
  useEffect(() => {
    const element = surface.current
    if (!element) return
    const report = () => {
      const bounds = element.getBoundingClientRect()
      const dpr = window.devicePixelRatio
      setViewport((current) =>
        current[0] === bounds.width && current[1] === bounds.height && current[2] === dpr
          ? current
          : [bounds.width, bounds.height, dpr],
      )
      if (!canvas) return
      try {
        canvas.resize(bounds.width, bounds.height, dpr, workspaceColor())
      } catch (error) {
        receiveCanvasError(error)
      }
    }
    report()
    const resize = new ResizeObserver(report)
    const theme = new MutationObserver(report)
    resize.observe(element)
    theme.observe(document.documentElement, { attributes: true, attributeFilter: ['class'] })
    window.addEventListener('resize', report)
    window.visualViewport?.addEventListener('resize', report)
    return () => {
      resize.disconnect()
      theme.disconnect()
      window.removeEventListener('resize', report)
      window.visualViewport?.removeEventListener('resize', report)
    }
  }, [canvas])

  // The canvas shows the whole of what it shows, a page or a spread, as a reader shows a page.
  const fit = useCallback(
    (width: number, height: number) => {
      const element = surface.current
      if (!element || !canvas) return
      const bounds = element.getBoundingClientRect()
      const dpr = window.devicePixelRatio
      const camera = containCamera(bounds.width * dpr, bounds.height * dpr, width, height)
      try {
        canvas.setView(camera.zoom, camera.translation)
      } catch (error) {
        receiveCanvasError(error)
      }
    },
    [canvas],
  )

  // The page last asked for, until the window shows a page.
  const requested = useRef<string | null>(null)
  useEffect(() => {
    requested.current = null
  }, [active])
  // The spread holding the page shown starts with its first page, which a page shown from
  // elsewhere, or the pairing shifting, moves to.
  useEffect(() => {
    if (!first || !active || first.id === active) return
    requested.current = null
    goToPage(first.id)
  }, [active, first])

  const show = (target: number) => {
    const page = shown[target] && pages[shown[target][0]]
    // Nothing to do on the page shown or the one already asked for. Back to the page shown
    // while a turn is unanswered isn't asked either: `goToPage` would drop that turn after the
    // canvas may already show its page, leaving the canvas and the chapter on different pages.
    if (!page || page.id === active || page.id === requested.current) return
    requested.current = page.id
    goToPage(page.id)
  }
  // A turn steps from the spread last asked for, so a quickly repeated key doesn't ask for the
  // same spread again before the window has answered; from the one shown when that's no
  // spread's first page any more.
  const turn = (by: number) => {
    const asked = requested.current
      ? shown.findIndex((spread) => pages[spread[0]]?.id === requested.current)
      : -1
    const target = turned(shown.length, asked < 0 ? at : asked, by)
    if (target !== null) show(target)
  }
  const latestTurn = useRef(turn)
  latestTurn.current = turn
  const latestShow = useRef(show)
  latestShow.current = show
  const spreadCount = useRef(shown.length)
  spreadCount.current = shown.length
  // The next spread's pages, cached once this spread shows, so a turn forward shows at once.
  const upcoming = useRef<string[]>([])
  upcoming.current = (shown[at + 1] ?? []).flatMap((page) => pages[page]?.id ?? [])

  // The facing page, once the canvas shows the spread's first page: its frame is cached in the
  // canvas, then shown beside it. The canvas drops it when another page shows.
  const [facing, setFacing] = useState<Facing | null>(null)
  const facingShown = facing?.with === canvasPage && facing.page === beside?.id ? facing : null
  const ready =
    canvas !== null &&
    canvasState.status === 'ready' &&
    canvasState.generation === canvasGeneration &&
    first !== undefined &&
    canvasPage === first.id
  const firstId = first?.id
  const besideId = beside?.id
  useEffect(() => {
    if (!ready || !canvas || !firstId) return
    let current = true
    const prefetchUpcoming = () =>
      void prefetchCanvasPages(upcoming.current)
        .then((prepared) => {
          for (const page of prepared) queryClient.setQueryData(preparedPageKey(page.page.id), page)
        })
        .catch(() => undefined)
    if (!besideId) {
      fit(pageWidth, pageHeight)
      try {
        canvas.clearFacing()
      } catch (error) {
        receiveCanvasError(error)
      }
      setFacing(null)
      prefetchUpcoming()
      return
    }
    void prefetchCanvasPages([besideId])
      .then((prepared) => {
        const page = prepared.find((candidate) => candidate.page.id === besideId)
        if (!current || !page) return
        queryClient.setQueryData(preparedPageKey(besideId), page)
        // Fitted first, so the spread's first frame is already whole.
        fit(...spreadSize({ width: pageWidth, height: pageHeight }, page.page.size))
        if (!canvas.setFacing(besideId, page.revision, side)) {
          canvas.clearFacing()
          setFacing(null)
          fit(pageWidth, pageHeight)
          return
        }
        setFacing({
          with: firstId,
          page: besideId,
          side,
          size: page.page.size,
          layers: page.page.layers,
        })
        prefetchUpcoming()
      })
      .catch((error: unknown) => {
        if (current) receiveCanvasError(error)
      })
    return () => {
      current = false
    }
  }, [besideId, canvas, canvasRevision, firstId, fit, pageHeight, pageWidth, ready, side])

  // A resize fits again what shows.
  const [width, height] = spreadSize(
    { width: pageWidth, height: pageHeight },
    facingShown?.size ?? null,
  )
  useEffect(() => {
    fit(width, height)
  }, [fit, height, viewport, width])

  // Where the pages the canvas shows lie in the window, once it shows this spread's.
  const camera = containCamera(viewport[0] * viewport[2], viewport[1] * viewport[2], width, height)
  const [place, facingPlace] = spreadPlaces(
    { width: pageWidth, height: pageHeight },
    facingShown?.size ?? null,
    facingShown?.side ?? side,
  )
  const placed =
    first && canvasPage === first.id
      ? [
          { page: first, at: place, size: { width: pageWidth, height: pageHeight } },
          ...(facingShown && beside
            ? [{ page: beside, at: facingPlace, size: facingShown.size }]
            : []),
        ]
      : []
  const frameOf = ([x, y]: [number, number], size: PageSize) =>
    cssFrame({ x, y, ...size, angle_degrees: 0 }, camera)

  // A block moved in the editor has a place of its own; any other is where its Japanese was.
  const activePage = usePage().data
  const moved = new Map<EntityId, Rect>()
  for (const layer of [
    ...(activePage?.id === first?.id ? (activePage?.layers ?? []) : []),
    ...(facingShown?.layers ?? []),
  ]) {
    const box = layer.type === 'text' && layer.geometry && bounds(layer.geometry.points)
    if (box) moved.set(layer.id, box)
  }
  const tags = useChapterTags().data
  const blocks = placed.flatMap(({ page, at: [x, y] }) =>
    (tags?.pages.find((tagged) => tagged.page === page.id)?.blocks ?? []).flatMap((block) => {
      const area = moved.get(block.layer) ?? block.area
      if (!area) return []
      const [left, top, right, bottom] = area
      const size = { width: right - left, height: bottom - top }
      return [{ block, frame: frameOf([x + left, y + top], size) }]
    }),
  )
  const [noting, setNoting] = useState<EntityId | null>(null)
  // A note's block is gone from the window once the page turns, and its box with it.
  useEffect(() => setNoting(null), [active])
  const noteOpen = blocks.some(({ block }) => block.layer === noting)
  const note = (layer: EntityId | null) => {
    setNoting(layer)
    if (!layer) root.current?.focus()
  }

  // The keys are the reader's from the start, not the Read button's, which Space would press.
  useEffect(() => root.current?.focus(), [])

  // The key that holds up the original page, until that same key comes up, whatever it types by
  // then, or the window loses the keyboard.
  const originalKey = useKoharuStore((state) => state.shortcuts.original)
  const [held, setHeld] = useState<string | null>(null)
  const original = held !== null
  useEffect(() => {
    if (held === null) return
    const up = (event: KeyboardEvent) => {
      if (event.code === held) setHeld(null)
    }
    const release = () => setHeld(null)
    window.addEventListener('keyup', up)
    window.addEventListener('blur', release)
    return () => {
      window.removeEventListener('keyup', up)
      window.removeEventListener('blur', release)
    }
  }, [held])

  useEffect(() => {
    const down = (event: KeyboardEvent) => {
      if (event.altKey || event.ctrlKey || event.metaKey || event.defaultPrevented) return
      // An open note keeps the keys even when a click beside it took the focus.
      if (noteOpen) return
      // A field, a control that takes these keys itself, or a dialog over the reader.
      const target = event.target
      if (
        target instanceof HTMLElement &&
        target.closest(`${FIELDS}, [role="dialog"], [role="alertdialog"]`)
      )
        return
      if (originalKey && shortcutKey(event) === originalKey) {
        event.preventDefault()
        setHeld(event.code)
        return
      }
      // Space on the indicator's buttons presses them, not turns the page.
      if (event.key === ' ' && event.target instanceof HTMLButtonElement) return
      const action = keyTurn(event.key, direction)
      if (action === null) return
      event.preventDefault()
      if (action === 'first') latestShow.current(0)
      else if (action === 'last') latestShow.current(spreadCount.current - 1)
      else latestTurn.current(action)
    }
    window.addEventListener('keydown', down)
    return () => window.removeEventListener('keydown', down)
  }, [direction, noteOpen, originalKey])

  const wheeling = useRef(0)
  const wheel = (event: WheelEvent) => {
    const now = performance.now()
    if (now - wheeling.current < wheelGap || Math.abs(event.deltaY) < 4) return
    wheeling.current = now
    turn(event.deltaY > 0 ? 1 : -1)
  }

  // A pointer press on a control gives the keys back to the reader, so Space turns the page and
  // the indicator can hide; a keyboard press (no click count) leaves the focus where it is.
  const refocus = (event: MouseEvent) => {
    if (event.detail > 0) root.current?.focus()
  }

  const flip = () => {
    const next: Turning = direction === 'rtl' ? 'ltr' : 'rtl'
    setDirection(next)
    remember(directionKey, next)
  }

  // The page indicator stays out of the page's way until the pointer comes near the bottom.
  const [indicating, setIndicating] = useState(false)
  const point = (event: PointerEvent) => {
    const bottom = event.currentTarget.getBoundingClientRect().bottom
    setIndicating(bottom - event.clientY < indicatorReach)
  }

  return (
    <div
      ref={root}
      tabIndex={-1}
      className='relative h-full min-h-0 overflow-hidden bg-[var(--surface-canvas)] outline-none'
      onPointerMove={point}
      onPointerLeave={() => setIndicating(false)}
    >
      <ActivityCenter />
      <div
        ref={surface}
        className='absolute inset-0'
        onWheel={wheel}
        onContextMenu={(event) => {
          event.preventDefault()
          // A note's box shows over the lettered page only, so it would wait for the key to come up.
          if (original) return
          const bounds = event.currentTarget.getBoundingClientRect()
          const at = blockAt(blocks, event.clientX - bounds.left, event.clientY - bounds.top)
          if (at) setNoting(at.block.layer)
        }}
      >
        <canvas
          ref={setElement}
          data-testid='reader-canvas'
          aria-hidden
          className='pointer-events-none absolute inset-0 block size-full'
        />
        {original &&
          placed.map(({ page, at, size }) => (
            <ReaderOriginal key={page.id} page={page} frame={frameOf(at, size)} />
          ))}
        {/* The halves turn pages. The pointer is the interface's, never the canvas's, so reading
            never edits; they take no focus, which would make Space press them as well. */}
        <button
          type='button'
          aria-label={left > 0 ? t('reader.next') : t('reader.previous')}
          tabIndex={-1}
          className='absolute inset-y-0 left-0 w-1/2 cursor-default outline-none'
          onPointerDown={(event) => event.preventDefault()}
          onClick={() => {
            root.current?.focus()
            turn(left)
          }}
        />
        <button
          type='button'
          aria-label={right > 0 ? t('reader.next') : t('reader.previous')}
          tabIndex={-1}
          className='absolute inset-y-0 right-0 w-1/2 cursor-default outline-none'
          onPointerDown={(event) => event.preventDefault()}
          onClick={() => {
            root.current?.focus()
            turn(right)
          }}
        />
        {canvasState.status === 'error' && (
          <div role='alert' className='absolute inset-x-0 top-3 z-20 flex justify-center px-3'>
            <div className='flex max-w-sm flex-col items-center gap-2 rounded-md border border-border bg-popover/95 p-3 text-center shadow-sm'>
              <p className='text-sm font-medium text-foreground'>{t('canvas.unavailable')}</p>
              {canvasState.error && (
                <p className='text-xs leading-relaxed text-muted-foreground'>
                  {canvasState.error.message}
                </p>
              )}
              <Button size='sm' variant='outline' className='mt-1' onClick={canvasState.retry}>
                {t('errors.tryAgain')}
              </Button>
            </div>
          </div>
        )}
      </div>
      {original ? (
        <div className='pointer-events-none absolute inset-x-0 top-3 flex justify-center'>
          <span className='rounded-full bg-foreground px-3 py-1 text-xs text-background shadow-sm'>
            {t('reader.original')}
          </span>
        </div>
      ) : (
        <ReaderNotes blocks={blocks} noting={noting} onNote={note} />
      )}
      <div
        className={cn(
          'pointer-events-none absolute inset-x-0 bottom-3 flex justify-center transition-opacity duration-150',
          indicating ? 'opacity-100' : 'opacity-0 focus-within:opacity-100',
        )}
      >
        <div
          className={cn(
            'flex items-center gap-2 rounded-full border border-border/60 bg-[var(--surface-panel)]/90 px-3 py-1 text-[10px] text-muted-foreground shadow-sm backdrop-blur',
            'focus-within:pointer-events-auto',
            indicating && 'pointer-events-auto',
          )}
        >
          <span className='tabular-nums'>
            {pages.length === 0 ? t('reader.noPages') : spreadLabel(spread, pages.length)}
          </span>
          {wide && (
            <Button
              size='sm'
              variant='ghost'
              className='h-6 gap-1 px-2 text-[10px] aria-pressed:bg-foreground/[0.07] aria-pressed:text-foreground'
              aria-pressed={firstAlone}
              onClick={(event) => {
                refocus(event)
                setShifted(!shifted)
              }}
            >
              <BookOpen className='size-3' />
              {t('reader.coverAlone')}
            </Button>
          )}
          <Button
            size='sm'
            variant='ghost'
            className='h-6 gap-1 px-2 text-[10px]'
            onClick={(event) => {
              refocus(event)
              flip()
            }}
          >
            <ArrowLeftRight className='size-3' />
            {direction === 'rtl' ? t('reader.rtl') : t('reader.ltr')}
          </Button>
        </div>
      </div>
    </div>
  )
}
