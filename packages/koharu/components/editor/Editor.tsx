'use client'

import { ColorSamplingProvider } from '@/components/controls/ColorSampling'
import { ActivityCenter } from '@/components/editor/ActivityCenter'
import { CanvasWorkspace } from '@/components/editor/CanvasWorkspace'
import { PageRail } from '@/components/editor/PageRail'
import { Reader } from '@/components/editor/Reader'
import { RightSidebar } from '@/components/editor/RightSidebar'
import { useKoharuStore } from '@/lib/store'
import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
  useDefaultLayout,
} from '@koharu/ui/components/resizable'

/** The editor, or, while reading, the reader alone without the page rail and the panels
 * (upstream koharu-rs/koharu@1cc47386). */
export function Editor() {
  const reading = useKoharuStore((state) => state.reading)
  // The widths a user drags the page rail and the right sidebar to are kept in the window's
  // localStorage, so they come back after Read mode and after a restart, as upstream's do.
  const layout = useDefaultLayout({
    id: 'editor',
    storage: typeof window === 'undefined' ? undefined : window.localStorage,
    onlySaveAfterUserInteractions: true,
  })
  return (
    <ColorSamplingProvider>
      <div className='min-h-0 flex-1 bg-transparent'>
        {reading ? (
          <Reader />
        ) : (
          <ResizablePanelGroup
            id='editor'
            orientation='horizontal'
            className='h-full min-h-0'
            defaultLayout={layout.defaultLayout}
            onLayoutChanged={layout.onLayoutChanged}
          >
            <ResizablePanel
              id='pages'
              defaultSize='18%'
              minSize='14%'
              maxSize='22%'
              collapsible
              collapsedSize='4%'
              className='min-h-0 overflow-hidden'
            >
              <PageRail />
            </ResizablePanel>
            <ResizableHandle className='w-0 bg-transparent' />
            <ResizablePanel
              id='canvas'
              defaultSize='58%'
              minSize='50%'
              className='workspace-corner-mask relative z-10 min-h-0 rounded-tl-2xl bg-transparent shadow-[var(--shadow-content)]'
            >
              {/* Fork: over the canvas only, so a running job never covers the sidebars' rows. */}
              <ActivityCenter />
              <CanvasWorkspace />
            </ResizablePanel>
            <ResizableHandle className='w-0 bg-transparent' />
            <ResizablePanel
              id='inspector'
              defaultSize='24%'
              // In pixels, so a window scaled to 150% still gives the tabs room; 320px stays under
              // maxSize (36%) down to the 900px window minimum.
              minSize='320px'
              maxSize='36%'
              collapsible
              collapsedSize='4%'
              className='min-h-0 overflow-hidden border-l border-border/40 bg-[var(--surface-panel)]'
            >
              <RightSidebar />
            </ResizablePanel>
          </ResizablePanelGroup>
        )}
      </div>
    </ColorSamplingProvider>
  )
}
