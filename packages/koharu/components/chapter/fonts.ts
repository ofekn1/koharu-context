'use client'

import { useQuery } from '@tanstack/react-query'

import { call } from '@/lib/backend'
import { useProject } from '@/lib/queries'
import { commands, type BlockType, type TagFont, type TagFonts } from '@koharu/bridge/protocol'

/** The tags a font is set for, in the Fonts tab's order. `not_text` isn't lettered. */
export const FONT_TAGS = [
  { type: 'dialogue', label: 'Dialogue' },
  { type: 'thought', label: 'Thought' },
  { type: 'narration', label: 'Narration' },
  { type: 'sfx', label: 'SFX' },
  { type: 'background', label: 'Background' },
  { type: 'offpanel', label: 'Off-panel' },
] as const satisfies readonly { type: Exclude<BlockType, 'not_text'>; label: string }[]

export type FontTag = (typeof FONT_TAGS)[number]['type']

export function tagLabel(type: BlockType): string {
  return FONT_TAGS.find((tag) => tag.type === type)?.label ?? 'Not text'
}

/** The tag whose font a block letters in: `not_text` takes dialogue's, as the backend does. */
export function fontTag(type: BlockType): FontTag {
  return type === 'not_text' ? 'dialogue' : type
}

/** The font a block tagged `type` letters in: its tag's, else dialogue's. */
export function fontFor(fonts: TagFonts, type: BlockType): TagFont | null {
  return fonts[fontTag(type)] ?? fonts.dialogue ?? null
}

export function hasFonts(fonts: TagFonts | null | undefined): boolean {
  return Boolean(fonts && FONT_TAGS.some((tag) => fonts[tag.type]))
}

export function sameFont(left: TagFont | null | undefined, right: TagFont | null | undefined) {
  return (
    (left?.font ?? null) === (right?.font ?? null) &&
    (left?.weight ?? null) === (right?.weight ?? null) &&
    (left?.style ?? null) === (right?.style ?? null)
  )
}

export function sameFonts(left: TagFonts, right: TagFonts): boolean {
  return FONT_TAGS.every((tag) => sameFont(left[tag.type], right[tag.type]))
}

/** A font's weight and style in words, empty for the family's regular face. */
export function fontDetail(font: TagFont): string {
  return [
    font.weight && font.weight !== 400 ? String(font.weight) : null,
    font.style !== 'normal' ? font.style : null,
  ]
    .filter(Boolean)
    .join(' ')
}

export const chapterFontsKey = ['cfmt-chapter-fonts'] as const

/** The open chapter's fonts and its series', keyed by the revision as the chapter's tags are, so
 * undo and every other edit refetch them. With `fresh`, read again whenever it's shown, since the
 * series' fonts can change while the chapter's revision stays the same. */
export function useChapterFonts({ fresh = false }: { fresh?: boolean } = {}) {
  const project = useProject().data
  return useQuery({
    queryKey: [...chapterFontsKey, project?.name ?? null, project?.revision ?? null],
    queryFn: () => call(commands.getChapterFonts),
    enabled: Boolean(project),
    placeholderData: (previous) => previous,
    ...(fresh && { staleTime: 0, refetchOnMount: 'always' as const }),
  })
}
