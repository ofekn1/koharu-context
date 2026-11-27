'use client'

import { useState } from 'react'

import { call } from '@/lib/backend'
import { commands, type BlockFont, type EntityId, type TagFont } from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import { ScrollArea } from '@koharu/ui/components/scroll-area'

import { useSeriesHome } from '../series/api'
import { goToPage } from './api'
import { ApplyFontsDialog } from './ApplyFontsDialog'
import {
  FONT_TAGS,
  fontDetail,
  fontFor,
  fontTag,
  hasFonts,
  sameFont,
  sameFonts,
  useChapterFonts,
} from './fonts'
import { typeColor } from './tags'

/** The Inspector's Type section with no block selected: the chapter's fonts, in one of four
 * states. It changes nothing by itself; applying the series' fonts goes through a dialog that asks
 * first. */
export function ChapterFonts() {
  const fonts = useChapterFonts({ fresh: true }).data
  const [applying, setApplying] = useState(false)
  if (!fonts) return <div className='p-2' data-testid='chapter-fonts' />
  const { chapter, series } = fonts
  const copy = chapter.copy
  const seriesFonts = series?.fonts ?? null
  const seriesHas = hasFonts(seriesFonts)
  const handSet = chapter.blocks.filter((block) => chapter.hand_set.includes(block.layer))
  const apply = series && seriesHas && (
    <div className='grid gap-1'>
      <Button variant='outline' size='xs' className='w-full' onClick={() => setApplying(true)}>
        Apply the series&apos; fonts…
      </Button>
      <span className='text-center text-[9px] text-muted-foreground'>
        Shows what changes and asks first.
      </span>
      <ApplyFontsDialog series={series} open={applying} onOpenChange={setApplying} />
    </div>
  )

  let body
  if (copy) {
    const follows = seriesFonts !== null && sameFonts(copy, seriesFonts)
    body = (
      <>
        {!follows && (
          <p className='rounded-md border border-amber-500/30 bg-amber-500/[0.08] px-2 py-1.5 text-[10px] leading-4'>
            {!series
              ? 'This project keeps the fonts per tag it took from a series.'
              : seriesHas
                ? `${series.title}'s fonts changed after this chapter took them. It keeps these until you apply the new ones.`
                : `${series.title} has no fonts per tag now. This chapter keeps the ones it took.`}
          </p>
        )}
        <Heading
          left={follows && series ? `Fonts · ${series.title}` : "This chapter's fonts"}
          right='Blocks'
        />
        <div className='grid gap-0.5'>
          {FONT_TAGS.map(({ type, label }) => {
            const own = copy[type] ?? null
            const now = seriesFonts && !follows ? fontFor(seriesFonts, type) : null
            const count = chapter.blocks.filter(
              (block) => fontTag(block.block_type) === type && !block.own,
            ).length
            return (
              <div
                key={type}
                className='grid grid-cols-[5rem_minmax(0,1fr)_2rem] items-start gap-1 text-[10px]'
              >
                <TagName type={type} label={label} />
                <span className='grid min-w-0'>
                  {own ? (
                    <FontName font={own} />
                  ) : (
                    <span className='text-muted-foreground'>Dialogue&apos;s</span>
                  )}
                  {seriesHas && !follows && !sameFont(fontFor(copy, type), now) && (
                    <span className='truncate text-[9px] text-amber-700 dark:text-amber-300'>
                      series now: {now ? fontText(now) : "Settings' fonts"}
                    </span>
                  )}
                </span>
                <span className='text-right text-muted-foreground tabular-nums'>{count}</span>
              </div>
            )
          })}
        </div>
        <HandSet
          blocks={handSet}
          label={(count) =>
            count === 1
              ? '1 block has a font of its own.'
              : `${count} blocks have a font of their own.`
          }
        />
        {follows ? (
          <p className='text-[10px] leading-4 text-muted-foreground'>
            <span className='text-emerald-600 dark:text-emerald-400'>✓</span> The series&apos;
            fonts, as they are now. Pick a block to give it a font of its own.{' '}
            {series && <SeriesFontsLink series={series.series} label="Change the series' fonts" />}
          </p>
        ) : (
          apply
        )}
      </>
    )
  } else if (series && seriesHas) {
    const common = chapter.blocks.length - handSet.length
    body = (
      <>
        <p className='text-[10px] leading-4 text-muted-foreground'>
          This chapter letters as it did before the series had fonts: each block in the font set on
          it, or else in Settings&apos; fonts.
        </p>
        <Heading left="Its blocks' fonts" right='Blocks' />
        <div className='grid grid-cols-[minmax(0,1fr)_2rem] gap-1 text-[10px]'>
          <span className='truncate'>{chapter.most_common ?? "Settings' fonts"}</span>
          <span className='text-right text-muted-foreground tabular-nums'>{common}</span>
        </div>
        <HandSet
          blocks={handSet}
          label={(count) =>
            count === 1
              ? '1 block is on another font, set by hand.'
              : `${count} blocks are on another font, set by hand.`
          }
        />
        {apply}
      </>
    )
  } else {
    body = (
      <>
        <p className='text-[11px] leading-4'>
          {series
            ? `${series.title} has no fonts per tag.`
            : 'Fonts per tag come only from a series.'}
        </p>
        <p className='text-[10px] leading-4 text-muted-foreground'>
          Each block letters in a font set on it, or else in Settings&apos; fonts. Pick a block to
          set its font.{' '}
          {series && <SeriesFontsLink series={series.series} label="Set the series' fonts" />}
        </p>
      </>
    )
  }

  return (
    <ScrollArea className='h-full'>
      <div className='grid min-w-0 gap-2 p-2' data-testid='chapter-fonts'>
        {body}
      </div>
    </ScrollArea>
  )
}

function Heading({ left, right }: { left: string; right: string }) {
  return (
    <div className='flex items-baseline justify-between text-[8px] font-medium tracking-[0.06em] text-muted-foreground uppercase'>
      <span className='truncate'>{left}</span>
      <span>{right}</span>
    </div>
  )
}

function TagName({ type, label }: { type: BlockFont['block_type']; label: string }) {
  return (
    <span className='flex items-center gap-1'>
      <span className='size-1.5 shrink-0 rounded-full' style={{ background: typeColor(type) }} />
      {label}
    </span>
  )
}

function fontText(font: TagFont): string {
  const detail = fontDetail(font)
  return detail ? `${font.font} ${detail}` : font.font
}

function FontName({ font }: { font: TagFont }) {
  const detail = fontDetail(font)
  return (
    <span className='truncate'>
      {font.font}
      {detail && <span className='text-muted-foreground'> {detail}</span>}
    </span>
  )
}

/** The blocks set by hand, with a link per page that turns to it and selects them there. */
function HandSet({ blocks, label }: { blocks: BlockFont[]; label: (count: number) => string }) {
  if (!blocks.length) return null
  const pages = new Map<EntityId, { number: number; layers: EntityId[] }>()
  for (const block of blocks) {
    const page = pages.get(block.page) ?? { number: block.page_number, layers: [] }
    page.layers.push(block.layer)
    pages.set(block.page, page)
  }
  return (
    <div className='text-[10px] leading-4 text-muted-foreground'>
      {label(blocks.length)} Select them on{' '}
      {[...pages].map(([page, { number, layers }], index) => (
        <span key={page}>
          {index > 0 && ', '}
          <button
            type='button'
            className='text-primary hover:underline'
            onClick={() => goToPage(page, layers)}
          >
            p. {number}
            {layers.length > 1 && ` (${layers.length})`}
          </button>
        </span>
      ))}
      .
    </div>
  )
}

/** Opens the series' Fonts tab, which closes the chapter, as going back to the series home does. */
function SeriesFontsLink({ series, label }: { series: string; label: string }) {
  const select = useSeriesHome((state) => state.select)
  const showTab = useSeriesHome((state) => state.showTab)
  return (
    <button
      type='button'
      className='text-primary hover:underline'
      title='Closes this chapter and opens the series page'
      onClick={() => {
        select(series)
        showTab('fonts')
        void call(commands.closeProject).catch(() => undefined)
      }}
    >
      {label}
    </button>
  )
}
