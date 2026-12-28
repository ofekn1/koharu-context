'use client'

import { Check, ChevronRight, Circle } from 'lucide-react'
import { memo, useEffect, useRef, useState, type KeyboardEvent, type MouseEvent } from 'react'

import { call } from '@/lib/backend'
import { pageKey, pagesKey, projectKey, queryClient, refresh, useProject } from '@/lib/queries'
import { useKoharuStore } from '@/lib/store'
import {
  commands,
  type Block,
  type BlockType,
  type ChapterTags,
  type Character,
  type EntityId,
  type LineEdit,
  type ProjectInfo,
} from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import { ScrollArea } from '@koharu/ui/components/scroll-area'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@koharu/ui/components/select'
import { Switch } from '@koharu/ui/components/switch'
import { Textarea } from '@koharu/ui/components/textarea'
import { cn } from '@koharu/ui/lib/utils'

import { useSidebar } from '../editor/sidebar'
import { useFeature } from '../preferences/features'
import {
  blockRange,
  cachedChapterTags,
  editLines,
  goToBlock,
  goToPage,
  review,
  selectedBlocks,
  tagBlocks,
  useBlockCrop,
  useChapterTags,
  useChapterView,
  useHoveredLine,
} from './api'
import { TypeName, whosWho } from './TagFields'
import {
  BLOCK_TYPES,
  characterName,
  CHECK_NAME,
  FLAG_KINDS,
  FLAG_TEXT,
  flagKinds,
  flagged,
  matches,
  typeColor,
  type FlagKind,
} from './tags'

/** Review's page list, opened into its lines (after upstream 0.84's Story tab: 0f787e5 for
 * the list, 2106bc5 for fields that grow to their text, 03a5ac0 and bfc85ac for the frames on the
 * canvas). Upstream's UI was rewritten, so this is the fork's own: the pages fold, the one on the
 * canvas open by itself, and each line is a row that Review's filter shapes. The single selected
 * line opens in place, where its Japanese and English are typed and its type and reviewed mark
 * set; the speaker and the rest of its tags stay in Properties. */
export function LineList({ chapter }: { chapter: ChapterTags }) {
  const filter = useChapterView((state) => state.filter)
  const flagKind = useChapterView((state) => state.flagKind)
  const setFilter = useChapterView((state) => state.setFilter)
  const selected = useKoharuStore((state) => state.selectedLayers)
  const active = useProject().data?.active_page ?? null
  const whosWhoOn = useFeature(whosWho)
  // Pages folded or opened by hand; the rest are open only while on the canvas.
  const [folded, setFolded] = useState<Record<EntityId, boolean>>({})
  const characters = chapter.series?.characters ?? []

  // The page turned to opens again, even if it was folded before.
  useEffect(() => {
    if (!active) return
    setFolded((current) => {
      if (!(active in current)) return current
      const { [active]: _, ...rest } = current
      return rest
    })
  }, [active])

  // A row's frame stays on the canvas only while the row is pointed at.
  useEffect(() => () => useHoveredLine.setState({ layer: null }), [])

  const chosen = selectedBlocks(chapter, selected)
  const one = chosen.length === 1 ? chosen[0] : undefined
  // The selection shows whatever the filter, so a line marked reviewed under Unreviewed stays.
  const shows = (block: Block) => matches(block, filter, flagKind) || selected.includes(block.layer)
  const total = chapter.pages.reduce((sum, page) => sum + page.blocks.length, 0)
  const matching = chapter.pages.reduce(
    (sum, page) => sum + page.blocks.filter((block) => matches(block, filter, flagKind)).length,
    0,
  )

  return (
    <>
      <NumbersSwitch />
      <ScrollArea className='-mx-1.5 min-h-24 flex-1'>
        <div
          className='grid gap-0.5 px-1.5'
          onMouseLeave={() => useHoveredLine.setState({ layer: null })}
        >
          {chapter.pages.map((page, index) => {
            const left = page.blocks.filter((block) => !block.tags.reviewed).length
            const doubts = page.blocks.filter((block) => flagged(block)).length
            const shown = page.blocks.filter(shows)
            // Under a filter, only the pages with a line it shows; every page under All.
            if (filter !== 'all' && !shown.length) return null
            const target = filter === 'all' ? page.blocks[0] : shown[0]
            const open = folded[page.page] ?? page.page === active
            return (
              <section key={page.page} className='grid min-w-0 gap-0.5'>
                <div
                  data-active={active === page.page}
                  className='flex h-8 min-w-0 items-center rounded-lg hover:bg-foreground/[0.05] data-[active=true]:bg-accent'
                >
                  <button
                    type='button'
                    aria-expanded={open}
                    aria-label={`${open ? 'Fold' : 'Open'} page ${index + 1}`}
                    disabled={!page.blocks.length}
                    className='flex h-full w-7 shrink-0 items-center justify-center text-muted-foreground hover:text-foreground disabled:opacity-40'
                    onClick={() => setFolded((current) => ({ ...current, [page.page]: !open }))}
                  >
                    <ChevronRight
                      className={cn('size-3.5 transition-transform', open && 'rotate-90')}
                    />
                  </button>
                  <button
                    type='button'
                    title='Shift+click selects every block on it the filter shows'
                    className='flex h-full min-w-0 flex-1 items-center gap-2.5 pr-2 text-left text-[13px]'
                    onClick={(event) => {
                      if (!target) {
                        goToPage(page.page)
                        return
                      }
                      // Shift+click: the page's blocks the filter shows, as one selection.
                      goToBlock(
                        target,
                        event.shiftKey && shown.length
                          ? shown.map((block) => block.layer)
                          : undefined,
                      )
                    }}
                  >
                    <span className='w-5 shrink-0 text-right text-muted-foreground tabular-nums'>
                      {index + 1}
                    </span>
                    <span className='min-w-0 flex-1 truncate'>{page.label}</span>
                    {doubts > 0 && (
                      <span className='text-amber-700 tabular-nums dark:text-amber-400'>
                        ! {doubts}
                      </span>
                    )}
                    <span
                      className={cn(
                        'w-14 shrink-0 text-right tabular-nums',
                        page.blocks.length && !left
                          ? 'text-emerald-700 dark:text-emerald-400'
                          : 'text-muted-foreground',
                      )}
                    >
                      {page.blocks.length === 0 ? 'no text' : left ? `${left} left` : '✓'}
                    </span>
                  </button>
                </div>
                {open &&
                  shown.map((block) =>
                    block === one ? (
                      <OpenRow
                        key={block.layer}
                        block={block}
                        number={page.blocks.indexOf(block) + 1}
                        characters={whosWhoOn ? characters : null}
                      />
                    ) : (
                      <LineRow
                        key={block.layer}
                        block={block}
                        number={page.blocks.indexOf(block) + 1}
                        speaker={
                          whosWhoOn && block.tags.block_type !== 'sfx'
                            ? speakerName(block.tags.speaker, characters)
                            : null
                        }
                        selected={selected.includes(block.layer)}
                        named={filter === 'flagged'}
                      />
                    ),
                  )}
              </section>
            )
          })}
          {filter !== 'all' && matching === 0 && (
            <div className='grid justify-items-start gap-1.5 px-2 py-1'>
              <p className='text-[12px] leading-5 text-muted-foreground'>
                {filter === 'flagged'
                  ? `No line is flagged${flagKind ? ` ${kindLabel(flagKind)}` : ''}.`
                  : 'No line is left to review.'}
              </p>
              <Button
                variant='outline'
                size='sm'
                className='h-7 text-[12px]'
                onClick={() => setFilter('all')}
              >
                Show all {total} lines
              </Button>
            </div>
          )}
        </div>
      </ScrollArea>
      {chosen.length > 1 && <SelectionBar count={chosen.length} />}
    </>
  )
}

/** The switch for each block's number on the canvas in reading order. */
function NumbersSwitch() {
  const numbers = useChapterView((state) => state.numbers)
  const setNumbers = useChapterView((state) => state.setNumbers)
  return (
    <label className='flex min-w-0 cursor-pointer items-center gap-2 text-[12px] text-muted-foreground'>
      <Switch checked={numbers} onCheckedChange={setNumbers} />
      <span className='truncate'>Numbers on the page</span>
    </label>
  )
}

/** How many rows a Shift+click selected, sent to Properties to be tagged as one. */
function SelectionBar({ count }: { count: number }) {
  return (
    <div className='flex min-w-0 items-center gap-2 rounded-lg bg-foreground/[0.04] px-2.5 py-1.5'>
      <span className='min-w-0 flex-1 truncate text-[12px] tabular-nums'>
        {count} lines selected
      </span>
      <Button
        variant='outline'
        size='sm'
        className='h-7 text-[12px]'
        onClick={() => useSidebar.getState().setPanel('properties')}
      >
        Tag in Properties
      </Button>
      <Button
        variant='ghost'
        size='sm'
        className='h-7 text-[12px]'
        onClick={() => useKoharuStore.getState().selectLayers([])}
      >
        Clear
      </Button>
    </div>
  )
}

function speakerName(id: string | null, characters: Character[]): string | null {
  if (!id) return null
  const character = characters.find((entry) => entry.id === id)
  return character ? characterName(character) : id
}

function kindLabel(kind: FlagKind): string {
  return FLAG_KINDS.find((entry) => entry.kind === kind)?.label ?? kind
}

/** Clicking a row selects its block on its page; Shift+click selects the rows from the selection's
 * anchor to it, on one page, as the canvas does, leaving out the rows the filter hides. */
function pick(block: Block, event: MouseEvent) {
  const selected = useKoharuStore.getState().selectedLayers
  if (event.shiftKey) {
    const range = blockRange(block.layer, selected)
    if (range) {
      const { filter, flagKind } = useChapterView.getState()
      const page = cachedChapterTags()?.pages.find((entry) => entry.page === block.page)
      const shown = new Set(
        (page?.blocks ?? [])
          .filter((entry) => matches(entry, filter, flagKind) || selected.includes(entry.layer))
          .map((entry) => entry.layer),
      )
      useKoharuStore.getState().selectLayers(range.filter((layer) => shown.has(layer)))
      return
    }
  }
  goToBlock(block)
}

/** A number in the type's colour, as on the canvas: filled, or outlined for a sound effect. */
export function Badge({ number, type }: { number: number; type: BlockType }) {
  const color = typeColor(type)
  const outlined = type === 'sfx'
  return (
    <span
      title={type}
      className='mt-px flex h-4.5 min-w-4.5 shrink-0 items-center justify-center rounded-[5px] border-[1.5px] px-1 text-[10px] leading-none font-semibold tabular-nums'
      style={
        outlined
          ? { borderColor: color, color }
          : { borderColor: color, backgroundColor: color, color: 'white' }
      }
    >
      {number}
    </span>
  )
}

/** A flag, or else the reviewed tick, or an empty circle for a line not reviewed yet. */
function Mark({ block }: { block: Block }) {
  if (flagged(block)) {
    return (
      <span
        className='w-4 shrink-0 text-center text-[13px] font-semibold text-amber-700 dark:text-amber-400'
        title='Flagged'
      >
        !
      </span>
    )
  }
  return block.tags.reviewed ? (
    <Check
      className='mt-0.5 size-4 shrink-0 text-emerald-600 dark:text-emerald-400'
      aria-label='Reviewed'
    />
  ) : (
    <Circle className='mt-0.5 size-4 shrink-0 text-muted-foreground/50' aria-label='Not reviewed' />
  )
}

/** One line: its number, speaker, English and Japanese, and its mark. Pointing at it outlines its
 * block on the canvas. Memoised, so a 30-page chapter's rows render again only when theirs change. */
const LineRow = memo(function LineRow({
  block,
  number,
  speaker,
  selected,
  named,
}: {
  block: Block
  number: number
  speaker: string | null
  selected: boolean
  /** Under Flagged, the row names its flags. */
  named: boolean
}) {
  const english = block.translation?.trim()
  return (
    <button
      type='button'
      data-line={block.layer}
      aria-pressed={selected}
      className='flex min-w-0 items-start gap-2 rounded-lg py-1.5 pr-2 pl-7 text-left hover:bg-foreground/[0.05] aria-pressed:bg-accent'
      onMouseEnter={() => useHoveredLine.setState({ layer: block.layer })}
      onClick={(event) => pick(block, event)}
    >
      <Badge number={number} type={block.tags.block_type} />
      <span className='grid min-w-0 flex-1 gap-0.5'>
        <span className='line-clamp-2 text-[12px] leading-4'>
          {speaker && <span className='font-semibold'>{speaker} </span>}
          {english ? english : <span className='text-muted-foreground italic'>No English</span>}
        </span>
        <span className='truncate text-[11px] leading-4 text-muted-foreground'>{block.source}</span>
        {named && flagged(block) && (
          <span className='truncate text-[11px] leading-4 text-amber-700 dark:text-amber-400'>
            {flagKinds(block).map(kindLabel).join(', ')}
          </span>
        )}
      </span>
      <Mark block={block} />
    </button>
  )
})

/** What a save changed in the line's flags: the checks that ran with it. */
type Saved = { revision: number; before: FlagKind[] }

/** The single selected line, open in place of its row: the line card and Previous/Next it replaces
 * are gone, and ↑/↓ and *Reviewed, next* step. Enter saves its Japanese and English as one undo step, through
 * `apply_line_edits` as find and replace does, and Esc puts them back; leaving a field saves it too,
 * so a step away keeps what was typed. */
function OpenRow({
  block,
  number,
  characters,
}: {
  block: Block
  number: number
  /** The cast, or null with the who's who tags off. */
  characters: Character[] | null
}) {
  const root = useRef<HTMLDivElement>(null)
  const [japanese, setJapanese] = useState<string | null>(null)
  const [english, setEnglish] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)
  const [saved, setSaved] = useState<Saved | null>(null)
  const project = useProject().data
  const loaded = !useChapterTags().isPlaceholderData

  useEffect(() => {
    root.current?.scrollIntoView?.({ block: 'nearest' })
  }, [])

  const save = async () => {
    if (saving) return
    const edits: LineEdit[] = []
    if (japanese !== null && japanese !== block.source) {
      edits.push({ layer: block.layer, field: 'japanese', text: japanese })
    }
    if (english !== null && english !== (block.translation ?? '')) {
      edits.push({ layer: block.layer, field: 'english', text: english.trim() ? english : '' })
    }
    if (!edits.length) {
      setJapanese(null)
      setEnglish(null)
      return
    }
    const before = flagKinds(block)
    setSaving(true)
    try {
      await editLines(edits)
      setJapanese(null)
      setEnglish(null)
      const revision = queryClient.getQueryData<ProjectInfo | null>(projectKey)?.revision
      if (revision !== undefined) setSaved({ revision, before })
    } catch {
      // The error toast says why; what was typed stays in the fields.
    } finally {
      setSaving(false)
    }
  }

  const putBack = () => {
    setJapanese(null)
    setEnglish(null)
  }

  const keys = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.nativeEvent.isComposing) return
    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault()
      void save()
    } else if (event.key === 'Escape') {
      event.preventDefault()
      putBack()
      // Put back first, so leaving the field has nothing to save.
      const field = event.currentTarget
      requestAnimationFrame(() => field.blur())
    }
  }

  const speaker = characters && block.tags.block_type !== 'sfx' ? block.tags.speaker : null
  const to = characters && block.tags.block_type !== 'sfx' ? block.tags.addressee : []
  const reviewed = block.tags.reviewed

  return (
    <div
      ref={root}
      data-line={block.layer}
      data-open
      className='grid min-w-0 gap-2 rounded-lg bg-accent p-2.5 pl-7'
      onMouseEnter={() => useHoveredLine.setState({ layer: block.layer })}
    >
      <div className='flex min-w-0 items-start gap-2'>
        <Badge number={number} type={block.tags.block_type} />
        <span className='min-w-0 flex-1 truncate text-[12px] leading-5'>
          {speaker ? (
            <span className='font-semibold'>{speakerName(speaker, characters ?? [])}</span>
          ) : (
            <span className='text-muted-foreground'>{block.tags.block_type}</span>
          )}
          {to.length > 0 && (
            <span className='text-muted-foreground'>
              {' → '}
              {to.map((id) => speakerName(id, characters ?? [])).join(', ')}
            </span>
          )}
        </span>
        <Mark block={block} />
      </div>

      {(block.flags.length > 0 || block.line_flags.length > 0) && (
        <div className='grid gap-0.5 rounded-md bg-amber-500/10 px-2 py-1 text-[11px] leading-4 text-amber-800 dark:text-amber-200'>
          {!reviewed && block.flags.map((flag) => <span key={flag}>{FLAG_TEXT[flag]}</span>)}
          {block.line_flags.map((flag) => (
            <span key={`${flag.check}:${flag.note}`}>
              <span className='font-medium'>{CHECK_NAME[flag.check]}:</span> {flag.note}
            </span>
          ))}
        </div>
      )}

      <Crop layer={block.layer} />

      <Textarea
        aria-label='Japanese'
        rows={1}
        className='field-sizing-content min-h-8 resize-none bg-background px-2 py-1 text-[13px] leading-5 md:text-[13px]'
        value={japanese ?? block.source}
        onChange={(event) => setJapanese(event.currentTarget.value)}
        onKeyDown={keys}
        onBlur={() => void save()}
      />
      <Textarea
        aria-label='English'
        rows={1}
        placeholder='No English'
        className='field-sizing-content min-h-8 resize-none border-primary/25 bg-background px-2 py-1 text-[13px] leading-5 md:text-[13px]'
        value={english ?? block.translation ?? ''}
        onChange={(event) => setEnglish(event.currentTarget.value)}
        onKeyDown={keys}
        onBlur={() => void save()}
      />

      {saved && loaded && (
        <SaveNote
          saved={saved}
          block={block}
          latest={project?.revision === saved.revision}
          onUndo={() => setSaved(null)}
        />
      )}

      <div className='flex min-w-0 items-center gap-2'>
        <Select
          value={block.tags.block_type}
          onValueChange={(value) =>
            value && void tagBlocks([block.layer], [{ block_type: value as BlockType }])
          }
        >
          <SelectTrigger size='sm' aria-label="The line's type" className='h-7 min-w-0 flex-1'>
            <SelectValue>
              <TypeName type={block.tags.block_type} />
            </SelectValue>
          </SelectTrigger>
          <SelectContent>
            {BLOCK_TYPES.map(({ type }) => (
              <SelectItem key={type} value={type}>
                <TypeName type={type} />
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <Button
          variant={reviewed ? 'ghost' : 'default'}
          size='sm'
          aria-pressed={reviewed}
          title={reviewed ? 'Reviewed: click to unmark it' : undefined}
          className={cn(
            'h-7 shrink-0 gap-1.5 text-[12px]',
            reviewed && 'text-emerald-700 dark:text-emerald-300',
          )}
          // Marking goes on to the next line the filter shows, as Properties' button does; a line
          // already reviewed is unmarked where it is.
          onClick={() =>
            reviewed ? void tagBlocks([block.layer], [{ reviewed: false }]) : review()
          }
        >
          <Check className='size-3.5' /> {reviewed ? 'Reviewed' : 'Reviewed, next'}
        </Button>
      </div>
    </div>
  )
}

/** What the checks changed with a save, and its Undo while it's still the last change made. */
function SaveNote({
  saved,
  block,
  latest,
  onUndo,
}: {
  saved: Saved
  block: Block
  latest: boolean
  onUndo: () => void
}) {
  const now = flagKinds(block)
  const cleared = saved.before.filter((kind) => !now.includes(kind)).map(kindLabel)
  const raised = now.filter((kind) => !saved.before.includes(kind)).map(kindLabel)
  const said = [
    'Saved.',
    cleared.length > 0 && `${cleared.join(', ')} cleared.`,
    raised.length > 0 && `Flagged ${raised.join(', ')}.`,
  ]
    .filter(Boolean)
    .join(' ')
  return (
    <div role='status' className='flex min-w-0 items-center gap-2 text-[11px] leading-4'>
      <span
        className={cn(
          'min-w-0 flex-1',
          raised.length ? 'text-amber-700 dark:text-amber-400' : 'text-muted-foreground',
        )}
      >
        {said}
      </span>
      {latest && (
        <Button
          variant='ghost'
          size='xs'
          className='h-6 shrink-0 text-[11px]'
          onClick={() => {
            onUndo()
            void call(commands.undo)
              .then(() => refresh(projectKey, pagesKey, pageKey))
              .catch(() => undefined)
          }}
        >
          Undo
        </Button>
      )}
    </div>
  )
}

/** The line's box on the original page, full width above its Japanese, to check the OCR. */
function Crop({ layer }: { layer: EntityId }) {
  const crop = useBlockCrop(layer)
  if (crop.error) return null
  return (
    <div className='grid min-h-12 place-items-center overflow-hidden rounded-md bg-background'>
      {crop.url && (
        // eslint-disable-next-line @next/next/no-img-element
        <img
          src={crop.url}
          alt='The line on the original page'
          draggable={false}
          className={cn(
            'max-h-36 max-w-full object-contain transition-opacity',
            crop.loading && 'opacity-40',
          )}
        />
      )}
    </div>
  )
}
