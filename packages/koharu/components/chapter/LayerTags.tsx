'use client'

import type { Block, ChapterTags, EntityId } from '@koharu/bridge/protocol'

import { useFeature } from '../preferences/features'
import { useChapterTags } from './api'
import { whosWho } from './TagFields'
import { characterName, flagged, typeColor } from './tags'

const indexes = new WeakMap<ChapterTags, Map<EntityId, Block>>()

function blockFor(chapter: ChapterTags, layer: EntityId): Block | undefined {
  let index = indexes.get(chapter)
  if (!index) {
    index = new Map(
      chapter.pages.flatMap((page) => page.blocks.map((block) => [block.layer, block])),
    )
    indexes.set(chapter, index)
  }
  return index.get(layer)
}

/** A text layer's row in the layer list: its type and speaker, a tick once reviewed and a mark
 * while flagged (a raised flag stays marked on a reviewed block). Upstream's own kind while the tags load. */
export function LayerTags({ layer, fallback }: { layer: EntityId; fallback: string }) {
  const chapter = useChapterTags().data
  const showSpeaker = useFeature(whosWho)
  const block = chapter ? blockFor(chapter, layer) : undefined
  if (!chapter || !block) return <>{fallback}</>
  const { block_type, reviewed } = block.tags
  const speaker = showSpeaker ? block.tags.speaker : null
  const character = chapter.series?.characters.find((entry) => entry.id === speaker)
  return (
    <span className='normal-case'>
      <span className='font-medium' style={{ color: typeColor(block_type) }}>
        {block_type}
      </span>
      {speaker && <> · {character ? characterName(character) : speaker}</>}
      {reviewed && <span className='text-emerald-600 dark:text-emerald-400'> ✓</span>}
      {flagged(block) && <span className='text-amber-600 dark:text-amber-400'> !</span>}
    </span>
  )
}
