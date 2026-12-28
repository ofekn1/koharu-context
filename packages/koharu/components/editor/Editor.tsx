'use client'

import { useSyncExternalStore, type ReactNode } from 'react'

import { ColorSamplingProvider } from '@/components/controls/ColorSampling'
import { ResizeEdge } from '@/components/controls/ResizeEdge'
import { useSizes } from '@/components/controls/sizes'
import { ActivityCenter } from '@/components/editor/ActivityCenter'
import { CanvasWorkspace } from '@/components/editor/CanvasWorkspace'
import { PageRail } from '@/components/editor/PageRail'
import { Reader } from '@/components/editor/Reader'
import { RightSidebar } from '@/components/editor/RightSidebar'
import { useKoharuStore } from '@/lib/store'

/** The editor, or, while reading, the reader alone without the page rail and the panels
 * (upstream koharu-rs/koharu@1cc47386). */
export function Editor() {
  const reading = useKoharuStore((state) => state.reading)
  return (
    <ColorSamplingProvider>
      <div className='min-h-0 flex-1 bg-transparent'>
        {reading ? (
          <Reader />
        ) : (
          <Panels pages={<PageRail />} inspector={<RightSidebar />}>
            {/* Fork: over the canvas only, so a running job never covers the sidebars' rows. */}
            <ActivityCenter />
            <CanvasWorkspace />
          </Panels>
        )}
      </div>
    </ColorSamplingProvider>
  )
}

/** What the page keeps, whatever the panels beside it take, in pixels. */
const CANVAS = 320
/** A panel folded to the window's side. */
const FOLDED = 48
/** The least each panel takes unfolded. They all fit in the 900px window minimum. */
const LEAST = { pages: 160, inspector: 320 }

/** The panels' widths and their limits in a window `across` pixels wide, from the widths the user
 * dragged them to. Those are in pixels and are never changed by the window, so a panel a narrow
 * window holds smaller is back once there's room, and only the user folds one. The page rail gives
 * way before the right sidebar. */
export function panelWidths(across: number, own: { pages?: number; inspector?: number }) {
  const panel = (part: 'pages' | 'inspector', share: number, most: number, beside: number) => {
    const least = LEAST[part]
    const initial = Math.max(least, across * share)
    const max = Math.max(least, Math.min(across * most, across - CANVAS - beside))
    const width =
      own[part] === FOLDED ? FOLDED : Math.min(max, Math.max(least, own[part] ?? initial))
    return { width, initial, min: least, max }
  }
  const inspector = panel('inspector', 0.24, 0.5, own.pages === FOLDED ? FOLDED : LEAST.pages)
  return { pages: panel('pages', 0.18, 0.3, inspector.width), inspector }
}

function onResize(changed: () => void) {
  window.addEventListener('resize', changed)
  return () => window.removeEventListener('resize', changed)
}

/** The page between its two panels, at the widths the user dragged them to. Apart from what's in
 * them, so a drag redraws only the widths. */
function Panels({
  pages,
  inspector,
  children,
}: {
  pages: ReactNode
  inspector: ReactNode
  children: ReactNode
}) {
  const across = useSyncExternalStore(
    onResize,
    () => window.innerWidth,
    () => 0,
  )
  const widths = panelWidths(across, {
    pages: useSizes((sizes) => sizes.pages),
    inspector: useSizes((sizes) => sizes.inspector),
  })
  const { width: rail, ...railLimits } = widths.pages
  const { width: sidebar, ...sidebarLimits } = widths.inspector
  return (
    <div className='flex h-full min-h-0'>
      <div id='pages' className='relative min-h-0 shrink-0' style={{ width: rail }}>
        <div className='h-full overflow-hidden'>{pages}</div>
        <ResizeEdge part='pages' label='Resize the page rail' fold={FOLDED} {...railLimits} />
      </div>
      <div
        id='canvas'
        className='workspace-corner-mask relative z-10 min-h-0 min-w-0 flex-1 rounded-tl-2xl bg-transparent shadow-[var(--shadow-content)]'
      >
        {children}
      </div>
      <div id='inspector' className='relative min-h-0 shrink-0' style={{ width: sidebar }}>
        <div className='h-full overflow-hidden border-l border-border/40 bg-[var(--surface-panel)]'>
          {inspector}
        </div>
        <ResizeEdge
          part='inspector'
          label='Resize the right sidebar'
          edge='left'
          fold={FOLDED}
          {...sidebarLimits}
        />
      </div>
    </div>
  )
}
