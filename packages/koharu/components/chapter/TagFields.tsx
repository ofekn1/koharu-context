'use client'

import { BookPlus, Check, ChevronDown, Flag, TriangleAlert, X } from 'lucide-react'
import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react'

import { call } from '@/lib/backend'
import { pageKey, pagesKey, projectKey, refresh } from '@/lib/queries'
import { useKoharuStore } from '@/lib/store'
import {
  commands,
  type Block,
  type BlockType,
  type Character,
  type ChapterTags,
  type EntityId,
  type Sfx,
  type TagEdit,
} from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import { Checkbox } from '@koharu/ui/components/checkbox'
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@koharu/ui/components/dropdown-menu'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectSeparator,
  SelectTrigger,
  SelectValue,
} from '@koharu/ui/components/select'
import { cn } from '@koharu/ui/lib/utils'

import { feature, useFeature } from '../preferences/features'
import { useSfxGlossary } from '../series/api'
import { answerFlag, clearFlag, review, selectedBlocks, tagBlocks, useChapterTags } from './api'
import { openGlossary } from './GlossaryDialog'
import { Stepping } from './Stepping'
import {
  ANSWERABLE,
  BLOCK_TYPES,
  characterName,
  CHECK_NAME,
  COMPUTED,
  FLAG_TEXT,
  RESERVED_SPEAKERS,
  typeColor,
} from './tags'

/** The who's who tags: a line's speaker, who it's spoken to and who it talks about. Off, they're
 * hidden wherever a line shows them and Send doesn't send them, but they stay on the lines. The
 * choice is Send's saved setting, which Send reads itself, one for every series. */
export const whosWho = feature({
  key: 'review.whos-who',
  saved: {
    read: () => commands.getSendSettings().then((settings) => settings.whos_who),
    write: (on) => call(commands.saveSendSettings, { whos_who: on }),
  },
  title: "Who's who tags",
  does: 'changes',
  appears: "Properties (the tags form and each layer's row), Send",
  on: false,
  off: 'Send leaves out spoken by, spoken to and talked about. Sonnet works them out itself; a smaller model translates worse without them. The fields are hidden, and the tags already set stay on the lines.',
})

const fieldLabel = 'text-[8px] font-medium tracking-[0.06em] text-muted-foreground uppercase'

// Base UI's select needs a value for "nobody".
const NO_SPEAKER = '__none__'

/** The value every block has, or undefined when they differ. */
function shared<T>(blocks: Block[], value: (block: Block) => T): T | undefined {
  const first = blocks[0] && value(blocks[0])
  return blocks.every((block) => value(block) === first) ? first : undefined
}

function Mixed() {
  return <span className='text-muted-foreground italic'>Mixed</span>
}

/** The key that mounts a TagForm again when the blocks change, so stepping away closes a dropdown
 * left open. */
function formKey(blocks: Block[]): string {
  return blocks.map((block) => block.layer).join()
}

/** Blocks' tags as dropdowns (the user's call, 2026-10-20), in Properties. Several
 * blocks share only Type and Speaker, each showing Mixed where they differ, and a change goes to
 * all of them as one undo step (the user's call). */
function TagForm({ blocks, chapter }: { blocks: Block[]; chapter: ChapterTags }) {
  const characters = chapter.series?.characters ?? []
  const one = blocks.length === 1 ? blocks[0] : undefined
  const edit = (change: TagEdit) =>
    void tagBlocks(
      blocks.map((block) => block.layer),
      [change],
    )
  const type = shared(blocks, (block) => block.tags.block_type)
  const speaker = shared(blocks, (block) => block.tags.speaker)
  const cast = characters.find((character) => character.id === speaker)
  const whosWhoShown = useFeature(whosWho)

  return (
    <div className='grid min-w-0 gap-1.5'>
      {one && one.flags.length > 0 && (
        <div className='grid gap-0.5 rounded-md bg-amber-500/10 px-1.5 py-1 text-[9px] leading-3 text-amber-800 dark:text-amber-200'>
          {one.flags.map((flag) => (
            <span key={flag} className='flex gap-1'>
              <TriangleAlert className='mt-px size-2.5 shrink-0' />
              {FLAG_TEXT[flag]}
            </span>
          ))}
        </div>
      )}

      {one && one.line_flags.length > 0 && (
        <div className='grid gap-0.5 rounded-md bg-orange-500/10 px-1.5 py-1 text-[9px] leading-3 text-orange-900 dark:text-orange-200'>
          {one.line_flags.map((flag) => (
            <span key={`${flag.check}:${flag.note}`} className='flex items-start gap-1'>
              <Flag className='mt-px size-2.5 shrink-0' />
              <span className='min-w-0 flex-1 break-words'>
                <span className='font-medium'>{CHECK_NAME[flag.check]}:</span> {flag.note}
              </span>
              {ANSWERABLE.has(flag.check) ? (
                <button
                  type='button'
                  className='-my-px shrink-0 font-medium underline underline-offset-2 opacity-80 hover:opacity-100'
                  title={`The check is wrong about this line. It comes back if the line's Japanese or English changes; otherwise it goes when ${COMPUTED[flag.check]}`}
                  onClick={() => void answerFlag(one.layer, flag.check)}
                >
                  Not a problem
                </button>
              ) : COMPUTED[flag.check] ? (
                <span
                  className='-my-0.5 shrink-0 opacity-70'
                  title={`Goes when the line passes the check: ${COMPUTED[flag.check]}`}
                >
                  auto
                </span>
              ) : (
                <Button
                  type='button'
                  variant='ghost'
                  size='icon'
                  className='-my-0.5 size-3.5 shrink-0'
                  aria-label='Clear this flag'
                  title='Clear this flag'
                  onClick={() => void clearFlag(one.layer, flag)}
                >
                  <X className='size-2.5' />
                </Button>
              )}
            </span>
          ))}
        </div>
      )}

      <Row label='Type'>
        <Select
          value={type ?? null}
          onValueChange={(value) => value && edit({ block_type: value as BlockType })}
        >
          <SelectTrigger size='sm' aria-label='Type' className='w-full min-w-0'>
            <SelectValue>{type ? <TypeName type={type} /> : <Mixed />}</SelectValue>
          </SelectTrigger>
          <SelectContent>
            {BLOCK_TYPES.map(({ type }) => (
              <SelectItem key={type} value={type}>
                <TypeName type={type} />
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </Row>

      {/* Under the Type, which a line is checked for first. */}
      <Stepping />

      {one && (
        <label className='flex items-center gap-1.5 text-[10px]'>
          <Checkbox
            checked={one.tags.translate}
            onCheckedChange={(translate) => edit({ translate })}
          />
          Translate
          <span className='text-[9px] text-muted-foreground'>off for text already in English</span>
        </label>
      )}

      {/* Measured in the harness: Sonnet works out who's who from the whole chapter, and a
          smaller model such as Gemma 4 31B needs these. An SFX has no speaker, so an sfx block
          picks from the SFX glossary in their place (the user's call, 2026-11-07). */}
      {type === 'sfx'
        ? one && <SfxPick block={one} />
        : whosWhoShown && (
            <WhosWho one={one} characters={characters} speaker={speaker} cast={cast} edit={edit} />
          )}

      {!chapter.series && (
        <p className='text-[9px] leading-3 text-muted-foreground'>
          {chapter.series_error
            ? `The series didn't load: ${chapter.series_error}`
            : "This project isn't a chapter of a series, so there are no characters to pick."}
        </p>
      )}
    </div>
  )
}

/** Speaker for every selected block, and Spoken to and Talked about for one. */
function WhosWho({
  one,
  characters,
  speaker,
  cast,
  edit,
}: {
  one: Block | undefined
  characters: Character[]
  speaker: string | null | undefined
  cast: Character | undefined
  edit: (change: TagEdit) => void
}) {
  return (
    <>
      <div className='flex min-w-0 items-baseline gap-1.5 pt-0.5'>
        <span className={fieldLabel}>Who's who</span>
        <span className='truncate text-[9px] text-muted-foreground'>
          optional, for a model smaller than Sonnet
        </span>
      </div>

      <Row label='Speaker'>
        <Select
          value={speaker === undefined ? null : (speaker ?? NO_SPEAKER)}
          onValueChange={(value) =>
            edit({ speaker: !value || value === NO_SPEAKER ? null : String(value) })
          }
        >
          <SelectTrigger size='sm' aria-label='Speaker' className='w-full min-w-0'>
            <SelectValue>
              {speaker === undefined ? (
                <Mixed />
              ) : speaker ? (
                cast ? (
                  characterName(cast)
                ) : (
                  speaker
                )
              ) : (
                <span className='text-muted-foreground'>—</span>
              )}
            </SelectValue>
          </SelectTrigger>
          <SelectContent>
            <SelectItem value={NO_SPEAKER}>
              <span className='text-muted-foreground'>— nobody —</span>
            </SelectItem>
            {characters.map((character) => (
              <SelectItem key={character.id} value={character.id}>
                <CharacterName character={character} />
              </SelectItem>
            ))}
            <SelectSeparator />
            {RESERVED_SPEAKERS.map((reserved) => (
              <SelectItem key={reserved} value={reserved}>
                {reserved}
              </SelectItem>
            ))}
            {speaker && !cast && !(RESERVED_SPEAKERS as readonly string[]).includes(speaker) && (
              <SelectItem value={speaker}>{speaker} (not in the cast)</SelectItem>
            )}
          </SelectContent>
        </Select>
      </Row>

      {one && (
        <>
          <Row label='Spoken to'>
            <NamesMenu
              label='Spoken to'
              ids={one.tags.addressee}
              characters={characters}
              onToggle={(character, on) => edit({ addressee: { character, on } })}
            />
          </Row>
          <Row label='Talked about'>
            <NamesMenu
              label='Talked about: third person, dropped subjects too'
              ids={one.tags.refers_to}
              characters={characters}
              onToggle={(character, on) => edit({ refers_to: { character, on } })}
            />
          </Row>
        </>
      )}
    </>
  )
}

/** An sfx block's pick from the shared SFX glossary. A pick writes the SFX's first Japanese
 * form and its English on the block as the user's, one undo step, so OCR leaves them. The block keeps
 * no link to the glossary: the dropdown shows the SFX whose text the block has now. */
function SfxPick({ block }: { block: Block }) {
  const glossary = useSfxGlossary()
  const sfx = glossary.data ?? []
  const current = sfx.findIndex(
    (entry) => entry.source_ja.includes(block.source) && entry.english === block.translation,
  )
  const pick = async (index: number) => {
    const entry = sfx[index]
    if (!entry || index === current) return
    try {
      await call(
        commands.applyLineEdits,
        [
          { layer: block.layer, field: 'japanese', text: entry.source_ja[0] ?? '' },
          { layer: block.layer, field: 'english', text: entry.english },
        ],
        'sfx',
      )
      await refresh(projectKey, pagesKey, pageKey)
    } catch {
      // The error toast says why; the block is as it was.
    }
  }

  return (
    <Row label='SFX'>
      <Select
        value={current < 0 ? null : String(current)}
        onValueChange={(value) => value !== null && void pick(Number(value))}
      >
        <SelectTrigger size='sm' aria-label='SFX' className='w-full min-w-0'>
          <SelectValue>
            {current < 0 ? (
              <span className='text-muted-foreground'>
                {glossary.isError
                  ? "The SFX glossary didn't load"
                  : sfx.length
                    ? 'Pick from the SFX glossary'
                    : 'The SFX glossary is empty'}
              </span>
            ) : (
              <SfxName sfx={sfx[current]} />
            )}
          </SelectValue>
        </SelectTrigger>
        <SelectContent>
          {sfx.map((entry, index) => (
            <SelectItem key={index} value={String(index)}>
              <SfxName sfx={entry} />
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </Row>
  )
}

function SfxName({ sfx }: { sfx: Sfx }) {
  return (
    <span title={sfx.note ?? undefined}>
      {sfx.english}
      <span className='ml-1.5 text-muted-foreground'>{sfx.source_ja.join(', ')}</span>
    </span>
  )
}

function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className='grid min-w-0 grid-cols-[4.75rem_minmax(0,1fr)] items-center gap-1.5'>
      <span className={fieldLabel}>{label}</span>
      {children}
    </div>
  )
}

export function TypeName({ type }: { type: BlockType }) {
  return (
    <span className='flex items-center gap-1.5'>
      <span className='size-2 shrink-0 rounded-full' style={{ background: typeColor(type) }} />
      {type}
    </span>
  )
}

function CharacterName({ character }: { character: Character }) {
  return (
    <span>
      {characterName(character)}
      {character.names_ja[0] && (
        <span className='ml-1.5 text-muted-foreground'>{character.names_ja[0]}</span>
      )}
    </span>
  )
}

/** Several characters, ticked in a menu that stays open. */
function NamesMenu({
  label,
  ids,
  characters,
  onToggle,
}: {
  label: string
  ids: string[]
  characters: Character[]
  onToggle: (character: string, on: boolean) => void
}) {
  const name = (id: string) => {
    const character = characters.find((entry) => entry.id === id)
    return character ? characterName(character) : id
  }
  const strays = ids.filter((id) => !characters.some((character) => character.id === id))
  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        aria-label={label}
        className='flex h-6 w-full min-w-0 items-center justify-between gap-1 rounded-md border border-input bg-transparent px-1.5 text-[11px] outline-none hover:bg-foreground/[0.03] focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 dark:bg-input/30 dark:hover:bg-input/50'
      >
        <span className={cn('truncate', !ids.length && 'text-muted-foreground')}>
          {ids.length ? ids.map(name).join(', ') : '—'}
        </span>
        <ChevronDown className='size-3.5 shrink-0 text-muted-foreground' />
      </DropdownMenuTrigger>
      <DropdownMenuContent className='min-w-44'>
        {characters.map((character) => (
          <DropdownMenuCheckboxItem
            key={character.id}
            className='text-[11px]'
            closeOnClick={false}
            checked={ids.includes(character.id)}
            onCheckedChange={(on) => onToggle(character.id, on)}
          >
            <CharacterName character={character} />
          </DropdownMenuCheckboxItem>
        ))}
        {strays.map((id) => (
          <DropdownMenuCheckboxItem
            key={id}
            className='text-[11px] text-destructive'
            closeOnClick={false}
            checked
            onCheckedChange={() => onToggle(id, false)}
          >
            {id} (not in the cast)
          </DropdownMenuCheckboxItem>
        ))}
        {characters.length === 0 && strays.length === 0 && (
          <p className='px-1.5 py-1 text-[10px] text-muted-foreground'>No characters</p>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

/** Marked reviewed, with a way back; or the button that marks them and goes on. */
function ReviewButton({ blocks, className }: { blocks: Block[]; className?: string }) {
  const reviewed = blocks.filter((block) => block.tags.reviewed).length
  if (reviewed === blocks.length) {
    return (
      <div className={cn('flex h-7 items-center gap-1', className)}>
        <span className='inline-flex items-center gap-1 text-[10px] font-medium text-emerald-700 dark:text-emerald-300'>
          <Check className='size-3' /> Reviewed
        </span>
        <Button
          type='button'
          variant='ghost'
          size='xs'
          className='ml-auto h-6 text-[10px]'
          onClick={() =>
            void tagBlocks(
              blocks.map((block) => block.layer),
              [{ reviewed: false }],
            )
          }
        >
          Unmark
        </Button>
      </div>
    )
  }
  return (
    <>
      {reviewed > 0 && (
        <p className='text-[9px] text-muted-foreground'>
          Reviewed: <Mixed />, {reviewed} of {blocks.length}
        </p>
      )}
      <Button
        type='button'
        size='sm'
        className={cn('h-7 gap-1.5 text-[11px]', className)}
        onClick={review}
      >
        <Check className='size-3.5' /> Reviewed, next
      </Button>
    </>
  )
}

/** Stage 2's tags for one text layer, under its Source and Translation in Properties. */
export function TagFields({ layer }: { layer: EntityId }) {
  const chapter = useChapterTags().data
  const root = useRef<HTMLDivElement>(null)
  const block = useMemo(
    () => chapter?.pages.flatMap((page) => page.blocks).find((entry) => entry.layer === layer),
    [chapter, layer],
  )
  const shown = block !== undefined

  // Next and Previous step from block to block, so keep the open one's fields in view.
  useEffect(() => {
    if (shown) root.current?.closest('[data-expanded]')?.scrollIntoView({ block: 'nearest' })
  }, [layer, shown])

  if (!chapter || !block) return null
  return (
    <div ref={root} className='grid min-w-0 gap-1.5 border-t border-border/60 pt-1.5'>
      <div className='flex min-w-0 items-center gap-1.5'>
        <span className={fieldLabel}>Tags</span>
        <span className='min-w-0 flex-1 truncate text-[9px] text-muted-foreground'>
          {!block.tagged && 'guessed from Koharu'}
        </span>
        {chapter.series && block.source.trim() && <AddToGlossary source={block.source} />}
      </div>
      <TagForm key={block.layer} blocks={[block]} chapter={chapter} />
      <ReviewButton blocks={[block]} className='w-full' />
    </div>
  )
}

/** Stage 2's tags for 2 or more selected text blocks, above Properties' layer list: Properties
 * opens a layer's own fields only while one layer is selected. */
export function SelectedTags() {
  const chapter = useChapterTags().data
  const selected = useKoharuStore((state) => state.selectedLayers)
  const blocks = useMemo(
    () => (chapter ? selectedBlocks(chapter, selected) : []),
    [chapter, selected],
  )
  const shown = blocks.length > 1

  if (!chapter || !shown) return null
  return (
    <div className='grid min-w-0 shrink-0 gap-1.5 border-b border-border/80 p-2'>
      <div className='flex min-w-0 items-center gap-1.5'>
        <span className={fieldLabel}>Tags</span>
        <span className='truncate text-[9px] text-muted-foreground tabular-nums'>
          {blocks.length} blocks selected
        </span>
      </div>
      <TagForm key={formKey(blocks)} blocks={blocks} chapter={chapter} />
      <ReviewButton blocks={blocks} className='w-full' />
    </div>
  )
}

/** The Japanese selected in the block's Source field, else the whole source. */
function selectedJapanese(source: string): string {
  const focused = document.activeElement
  let picked = ''
  if (focused instanceof HTMLTextAreaElement || focused instanceof HTMLInputElement) {
    picked = focused.value.slice(focused.selectionStart ?? 0, focused.selectionEnd ?? 0)
  }
  picked = (picked || window.getSelection()?.toString() || '').trim()
  return picked && source.includes(picked) ? picked : source.trim()
}

/** Opens the glossary on a new character or term with the block's Japanese filled in, beside
 * the Source field it reads. */
function AddToGlossary({ source }: { source: string }) {
  // Read as the button is pressed, before the press moves the focus and clears the selection.
  const [japanese, setJapanese] = useState('')
  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        onPointerDown={() => {
          setJapanese(selectedJapanese(source))
        }}
        render={
          <Button
            variant='outline'
            size='xs'
            className='h-5 shrink-0 gap-1 px-1.5 text-[9px]'
            title='Add to glossary: the Japanese selected in Source, or the whole line'
          />
        }
      >
        <BookPlus className='size-3' /> Add to glossary
      </DropdownMenuTrigger>
      <DropdownMenuContent align='end' className='min-w-52'>
        {(['character', 'term'] as const).map((kind) => (
          <DropdownMenuItem
            key={kind}
            className='h-8 text-[13px]'
            onClick={() => openGlossary({ kind, japanese: japanese || source.trim() })}
          >
            Add as a {kind}
            <span className='ml-auto max-w-24 truncate pl-2 text-muted-foreground'>{japanese}</span>
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  )
}
