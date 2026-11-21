'use client'

import { ChevronDown, ChevronUp } from 'lucide-react'

import type { EntityId } from '@koharu/bridge/protocol'
import { cn } from '@koharu/ui/lib/utils'

import { feature, setFeature, useFeature } from '../preferences/features'
import { useBlockCrop, useChapterTags } from './api'

export const lineCrop = feature({
  key: 'review.line-crop',
  title: 'Line crop',
  does: 'hides',
  appears: "Properties, above a line's Japanese",
  off: 'You check OCR against the canvas instead. Nothing else changes.',
  inPlace:
    'the crop itself: the arrow at its corner hides it, and the line left in its place shows it.',
  on: false,
})

/** The line's box on the original page, shrunk only to fit, so its OCR can be checked without
 * zooming the canvas. Properties shows it above the Japanese it's there to check,
 * in a frame of fixed height, so the fields and *Reviewed, next* under it stay put. Only for
 * a block of the open chapter. It's wanted while checking OCR and in the way while lettering, so
 * it hides from its own corner, down to one line that shows it again: the same choice as Settings'
 * Line crop. */
export function BlockCrop({ layer }: { layer: EntityId }) {
  const on = useFeature(lineCrop)
  const chapter = useChapterTags().data
  const ours = chapter?.pages.some((page) => page.blocks.some((block) => block.layer === layer))
  if (!ours) return null
  if (!on) {
    return (
      <button
        type='button'
        className='flex items-center gap-1 justify-self-start text-left text-[12px] text-muted-foreground hover:text-foreground'
        onClick={() => void setFeature(lineCrop, true)}
      >
        <ChevronDown className='size-3.5' /> Show the line on the page
      </button>
    )
  }
  return <Crop layer={layer} />
}

function Crop({ layer }: { layer: EntityId }) {
  const crop = useBlockCrop(layer)
  if (crop.error) {
    return <p className='text-[12px] text-muted-foreground'>No box to show for this line</p>
  }
  return (
    <div className='relative grid h-56 place-items-center overflow-hidden rounded-md bg-background'>
      {crop.url && (
        // eslint-disable-next-line @next/next/no-img-element
        <img
          src={crop.url}
          alt='The line on the original page'
          draggable={false}
          className={cn(
            'max-h-56 max-w-full object-contain transition-opacity',
            crop.loading && 'opacity-40',
          )}
        />
      )}
      <button
        type='button'
        aria-label='Hide the line on the page'
        title='Hide the line on the page (Line crop in Settings, Features)'
        className='absolute top-1 right-1 flex size-6 items-center justify-center rounded-md bg-background/80 text-muted-foreground hover:text-foreground'
        onClick={() => void setFeature(lineCrop, false)}
      >
        <ChevronUp className='size-3.5' />
      </button>
    </div>
  )
}
