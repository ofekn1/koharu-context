'use client'

import { RotateCcw } from 'lucide-react'
import { useMemo, useState } from 'react'

import {
  FONT_TAGS,
  fontDetail,
  hasFonts,
  sameFonts,
  type FontTag,
} from '@/components/chapter/fonts'
import { typeColor } from '@/components/chapter/tags'
import { FontPicker, FontPreviewLabel } from '@/components/controls/FontPicker'
import {
  findFontFamily,
  nearestFontWeight,
  usableFontStyles,
  usableFontWeights,
} from '@/components/editor/Inspector'
import { call } from '@/lib/backend'
import { useFonts } from '@/lib/queries'
import {
  commands,
  type ChapterState,
  type FontFamily,
  type FontStyle,
  type Series,
  type TagFont,
  type TagFonts,
} from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@koharu/ui/components/select'

import { refreshSeries } from './api'

/** What "Start from the suggested fonts" sets: fonts from the catalog the renderer pins, by the
 * catalog's family names. Off-panel text letters in dialogue's. */
const SUGGESTED: TagFonts = {
  dialogue: { font: 'CCWildWords' },
  thought: { font: 'Anime Ace 3 BB', style: 'italic' },
  narration: { font: 'CCVictorySpeech' },
  sfx: { font: 'CreativeBlock BB' },
  background: { font: 'Ashcan BB' },
  offpanel: null,
}

const STYLE_NAMES: Record<FontStyle, string> = {
  normal: 'Regular',
  italic: 'Italic',
  oblique: 'Oblique',
}

/** The series' Fonts tab: a font per Review tag, saved as it's picked. No chapter changes with it:
 * each keeps its own copy until the fonts are applied in it. */
export function FontsEditor({ series, chapters }: { series: Series; chapters: ChapterState[] }) {
  const families = useFonts().data ?? []
  const saved = useMemo(() => series.fonts ?? {}, [series.fonts])
  // The picks shown while a save is on its way, so a row doesn't flick back.
  const [pending, setPending] = useState<TagFonts | null>(null)
  const fonts = pending ?? saved
  const empty = !hasFonts(fonts)

  const save = async (next: TagFonts) => {
    setPending(next)
    try {
      await call(commands.setSeriesFonts, series.series, next)
      await refreshSeries(series.series)
    } catch {
      // The error toast says why; the saved fonts show again.
    } finally {
      setPending(null)
    }
  }
  const setTag = (tag: FontTag, font: TagFont | null) => void save({ ...fonts, [tag]: font })

  const { current, older } = useMemo(() => {
    const current: string[] = []
    const older: string[] = []
    for (const chapter of chapters) {
      if (chapter.fonts && sameFonts(chapter.fonts, saved)) current.push(chapter.id)
      else older.push(chapter.id)
    }
    return { current, older }
  }, [chapters, saved])

  return (
    <div className='grid gap-3' data-testid='series-fonts'>
      <p className='max-w-3xl text-[11px] leading-5 text-muted-foreground'>
        Each tag&apos;s font for this series&apos; chapters. Dialogue&apos;s is the default: a block
        with no tag, or a tag left empty here, letters in it. Saved as you pick.
      </p>

      <div className='overflow-hidden rounded-lg border border-border/70'>
        {empty && (
          <div className='grid gap-2 border-b border-border/60 bg-foreground/[0.03] p-3'>
            <div>
              <div className='text-[12px] font-medium'>No fonts yet</div>
              <p className='text-[11px] leading-5 text-muted-foreground'>
                Chapters letter as today: in a font set on the block, or else in Settings&apos;
                fonts. Set any tag below, or start from the suggested fonts.
              </p>
            </div>
            <div>
              <Button
                variant='outline'
                size='sm'
                className='text-[11px]'
                disabled={pending !== null}
                onClick={() => void save(SUGGESTED)}
              >
                Start from the suggested fonts
              </Button>
            </div>
            <p className='flex flex-wrap gap-x-3 gap-y-1 text-[10px] text-muted-foreground'>
              {FONT_TAGS.map(({ type, label }) => {
                const font = SUGGESTED[type]
                return (
                  <span key={type}>
                    {label}:{' '}
                    {font ? (
                      <span className='text-foreground'>
                        {font.font}
                        {fontDetail(font) && ` ${fontDetail(font)}`}
                      </span>
                    ) : (
                      "Dialogue's"
                    )}
                  </span>
                )
              })}
            </p>
          </div>
        )}
        <div className='grid grid-cols-[8rem_minmax(10rem,16rem)_5.5rem_6.5rem_minmax(0,1fr)_2rem] items-center gap-2 border-b border-border/60 px-3 py-1.5 text-[9px] font-medium tracking-[0.06em] text-muted-foreground uppercase'>
          <span>Tag</span>
          <span>Font</span>
          <span>Weight</span>
          <span>Style</span>
          <span>Looks like</span>
          <span />
        </div>
        {FONT_TAGS.map(({ type, label }) => (
          <FontRow
            key={type}
            type={type}
            label={label}
            font={fonts[type] ?? null}
            dialogue={type === 'dialogue' ? null : (fonts.dialogue ?? null)}
            families={families}
            disabled={pending !== null}
            onChange={(font) => setTag(type, font)}
          />
        ))}
      </div>

      {chapters.length > 0 && !empty && (
        <div className='grid gap-2 sm:grid-cols-2'>
          <div className='rounded-lg border border-border/70 p-3' data-testid='fonts-current'>
            <div className='text-[11px] font-medium'>
              <span className='text-emerald-600 dark:text-emerald-400'>On these fonts</span> ·{' '}
              {current.length} {current.length === 1 ? 'chapter' : 'chapters'}
            </div>
            <p className='mt-1 text-[11px] text-muted-foreground'>
              {current.length ? current.join(', ') : 'None yet.'}
            </p>
          </div>
          <div className='rounded-lg border border-border/70 p-3' data-testid='fonts-older'>
            <div className='text-[11px] font-medium'>
              On older fonts · {older.length} {older.length === 1 ? 'chapter' : 'chapters'}
            </div>
            <p className='mt-1 text-[11px] text-muted-foreground'>
              {older.length
                ? `${older.join(', ')}. Each keeps its look until you apply these fonts in it, from the Inspector with no block selected.`
                : 'None.'}
            </p>
          </div>
        </div>
      )}
    </div>
  )
}

function FontRow({
  type,
  label,
  font,
  dialogue,
  families,
  disabled,
  onChange,
}: {
  type: FontTag
  label: string
  font: TagFont | null
  /** Dialogue's font, which a tag left empty letters in. Null on dialogue's own row. */
  dialogue: TagFont | null
  families: FontFamily[]
  disabled: boolean
  onChange: (font: TagFont | null) => void
}) {
  const family = font ? findFontFamily(families, font.font) : undefined
  const styles = usableFontStyles(family)
  const style = font?.style && styles.includes(font.style) ? font.style : (styles[0] ?? 'normal')
  const weights = usableFontWeights(family, style)
  const weight = font?.weight ?? nearestFontWeight(weights, 400)
  const shown = font ?? dialogue
  const shownFamily = shown ? findFontFamily(families, shown.font) : undefined

  return (
    <div
      className='grid grid-cols-[8rem_minmax(10rem,16rem)_5.5rem_6.5rem_minmax(0,1fr)_2rem] items-center gap-2 border-b border-border/40 px-3 py-1.5 last:border-b-0'
      data-testid={`series-font-${type}`}
    >
      <span className='flex items-center gap-1.5 text-[11px] font-medium'>
        <span className='size-2 shrink-0 rounded-full' style={{ background: typeColor(type) }} />
        {label}
        {type === 'dialogue' && (
          <span className='rounded-full border border-border px-1.5 text-[9px] font-normal text-muted-foreground'>
            default
          </span>
        )}
      </span>
      <FontPicker
        value={font?.font ?? ''}
        families={families}
        disabled={disabled}
        size='sm'
        ariaLabel={`${label} font`}
        placeholder={
          type === 'dialogue'
            ? "Settings' fonts"
            : dialogue
              ? `Dialogue's font (${dialogue.font})`
              : "Dialogue's font"
        }
        onChange={(name) => {
          const next = findFontFamily(families, name)
          const nextStyles = usableFontStyles(next)
          const nextStyle = nextStyles.includes(style) ? style : (nextStyles[0] ?? 'normal')
          const nextWeight = nearestFontWeight(usableFontWeights(next, nextStyle), weight)
          onChange({
            font: name,
            weight: nextWeight === 400 ? null : nextWeight,
            style: nextStyle === 'normal' ? null : nextStyle,
          })
        }}
      />
      {font ? (
        <Select
          disabled={disabled}
          value={String(weight)}
          onValueChange={(value) =>
            onChange({ ...font, weight: Number(value) === 400 ? null : Number(value) })
          }
        >
          <SelectTrigger size='sm' aria-label={`${label} weight`} className='w-full min-w-0'>
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {weights.map((value) => (
              <SelectItem key={value} value={String(value)}>
                {value}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      ) : (
        <span className='pl-2 text-[11px] text-muted-foreground'>—</span>
      )}
      {font ? (
        <Select
          disabled={disabled}
          value={style}
          onValueChange={(value) => {
            const nextStyle = value as FontStyle
            const nextWeight = nearestFontWeight(usableFontWeights(family, nextStyle), weight)
            onChange({
              ...font,
              style: nextStyle === 'normal' ? null : nextStyle,
              weight: nextWeight === 400 ? null : nextWeight,
            })
          }}
        >
          <SelectTrigger size='sm' aria-label={`${label} style`} className='w-full min-w-0'>
            <SelectValue>{STYLE_NAMES[style]}</SelectValue>
          </SelectTrigger>
          <SelectContent>
            {styles.map((value) => (
              <SelectItem key={value} value={value}>
                {STYLE_NAMES[value]}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      ) : (
        <span className='pl-2 text-[11px] text-muted-foreground'>—</span>
      )}
      <span className={font ? 'h-5 min-w-0' : 'h-5 min-w-0 opacity-50'}>
        {shownFamily && <FontPreviewLabel family={shownFamily} className='h-5 w-full' />}
      </span>
      {font && type !== 'dialogue' ? (
        <Button
          variant='ghost'
          size='icon-xs'
          disabled={disabled}
          aria-label={`Use Dialogue's font for ${label}`}
          title="Use Dialogue's font"
          onClick={() => onChange(null)}
        >
          <RotateCcw />
        </Button>
      ) : font ? (
        <Button
          variant='ghost'
          size='icon-xs'
          disabled={disabled}
          aria-label="Use Settings' fonts for Dialogue"
          title="Clear: Settings' fonts"
          onClick={() => onChange(null)}
        >
          <RotateCcw />
        </Button>
      ) : (
        <span />
      )}
    </div>
  )
}
