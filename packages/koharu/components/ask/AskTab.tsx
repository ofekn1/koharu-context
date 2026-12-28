'use client'

import { Check, ChevronDown, ChevronUp, ImageIcon, Send } from 'lucide-react'
import { useEffect, useRef, useState, type ReactNode } from 'react'

import { useKoharuStore } from '@/lib/store'
import type {
  AskedLine,
  AskLines,
  ChapterSend,
  EntityId,
  GlossaryEntry,
  ReadsImages,
  SendModel,
  Setup,
  Turn,
  VersionLine,
} from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import { Spinner } from '@koharu/ui/components/spinner'
import { Switch } from '@koharu/ui/components/switch'
import { Textarea } from '@koharu/ui/components/textarea'
import { cn } from '@koharu/ui/lib/utils'

import { ModelPicker, pickKey, useCallModel } from '../chapter/ModelPicker'
import {
  atContext,
  contextFor,
  loadLocal,
  needsLoad,
  useLocalModel,
  useLocalServer,
} from '../chapter/models'
import { dollars, isLocal, useChapterSend, useSendModels } from '../chapter/send'
import { StopSend, useElapsed } from '../chapter/SendPanel'
import { errorText } from '../series/format'
import {
  askQuestion,
  endPreview,
  newAsk,
  openEarlier,
  preview,
  setSetup,
  undoWrite,
  useAskEstimate,
  useAskLines,
  useAsks,
  useAskState,
  useReadsImages,
  writeVersion,
  type OpenAsk,
} from './ask'

/** The least context a model on this PC is loaded with for an ask, in tokens. */
const LOCAL_CONTEXT = 16_384

const STARTERS = ['What does this play on?', '3 less literal versions', 'Is the tone right?']

/** "page 7", "pages 7–8" or "pages 3, 5 and 7". */
function pagesText(pages: number[]): string {
  if (pages.length === 1) return `page ${pages[0]}`
  const last = pages[pages.length - 1]
  const consecutive = pages.every((page, n) => n === 0 || page === pages[n - 1] + 1)
  return consecutive
    ? `pages ${pages[0]}–${last}`
    : `pages ${pages.slice(0, -1).join(', ')} and ${last}`
}

/** "3 lines on page 7", by counts: the IDs of a few lines confused more than they said. */
function linesOnPages(count: number, pages: number[]): string {
  const lines = `${count} line${count === 1 ? '' : 's'}`
  return pages.length === 0 ? lines : `${lines} on ${pagesText(pages)}`
}

/** "a, b and c". */
const listed = (items: string[]) =>
  items.length < 2 ? items.join('') : `${items.slice(0, -1).join(', ')} and ${items.at(-1)}`

const capitalized = (text: string) => text.charAt(0).toUpperCase() + text.slice(1)

const pagesOf = (lines: AskedLine[]) => [
  ...new Set(lines.filter((line) => line.rewrite).map((line) => line.page)),
]

/** "25 min ago", "yesterday", or the date. */
function ago(at: string): string {
  const then = Date.parse(at)
  if (Number.isNaN(then)) return ''
  const minutes = Math.round((Date.now() - then) / 60_000)
  if (minutes < 1) return 'now'
  if (minutes < 60) return `${minutes} min ago`
  const hours = Math.round(minutes / 60)
  if (hours < 24) return `${hours} h ago`
  if (hours < 48) return 'yesterday'
  return new Date(then).toLocaleDateString()
}

/** The Ask tab: a chat about a few lines whose English came out wrong. What the model gets
 * is the lines in reading order, each to rewrite or for context, with the characters and terms that
 * come up in them and the series text; the chat answers freely or with versions to use, edit or ask
 * more like. Ask has its own model, from Send's picker. */
export function AskTab() {
  const send = useChapterSend().data
  if (!send) {
    return (
      <p className='px-4 py-8 text-center text-[12px] text-muted-foreground'>No chapter is open.</p>
    )
  }
  return <AskChapter send={send} />
}

function AskChapter({ send }: { send: ChapterSend }) {
  const chapter = `${send.series}/${send.chapter}`
  const selected = useKoharuStore((state) => state.selectedLayers)
  const stored = useAskState((state) => state.open)
  const open = stored?.chapter === chapter ? stored : null
  const lines = useAskLines(open?.setup ?? null)
  const model = useAskModel(send)
  // Unsloth Studio says whether a model reads images only while it's loaded, so it's asked again
  // once the model loads: the tab stays mounted, so nothing else would.
  const loaded = useLocalModel(model).data?.loaded
  const reads = useReadsImages(model, loaded).data
  const [changing, setChanging] = useState(false)
  const [menu, setMenu] = useState(false)

  // An ask with nothing asked yet follows the selection; one with a thread offers to take it.
  useEffect(() => {
    if (selected.length === 0) return
    const current = useAskState.getState().open
    if (!current || current.chapter !== chapter || (current.id === null && !current.turns.length)) {
      newAsk(chapter, selected, send.series_text)
    }
  }, [selected, chapter, send.series_text])

  const data = lines.data
  const rewrite = data?.lines.filter((line) => line.rewrite) ?? []
  const others = open
    ? selected.filter((layer) => !open.setup.lines.some((line) => line.layer === layer))
    : []
  const started = Boolean(open?.turns.length)
  // The setup folds to its summary from the first question on, while the reply is still coming,
  // so the thread has room for it.
  const running = useAskState((state) => state.started) !== null
  const asked = started || running

  // Clear Change when a first ask fails or stops before a reply, so the retry still folds.
  useEffect(() => {
    if (!asked) setChanging(false)
  }, [asked])

  return (
    <div className='relative flex min-h-0 flex-1 flex-col text-[13px] leading-[18px]'>
      <div className='flex shrink-0 items-center gap-1.5 px-3 pt-2.5 pb-2'>
        <span className='min-w-0 flex-1 truncate text-[14px] font-semibold'>
          {open && data ? linesOnPages(rewrite.length, pagesOf(data.lines)) : 'Ask'}
        </span>
        <Button
          variant={menu ? 'secondary' : 'ghost'}
          size='sm'
          className='h-7 gap-1 px-2 text-[12px] text-muted-foreground'
          aria-expanded={menu}
          onClick={() => setMenu(!menu)}
        >
          Earlier asks
          {menu ? <ChevronUp className='size-3' /> : <ChevronDown className='size-3' />}
        </Button>
        {open && (
          <Button
            variant='outline'
            size='sm'
            className='h-7 px-2.5 text-[12px]'
            disabled={selected.length === 0}
            title={selected.length === 0 ? 'Select the lines to ask about on the page' : undefined}
            onClick={() => {
              newAsk(chapter, selected, send.series_text)
              setChanging(false)
            }}
          >
            New ask
          </Button>
        )}
      </div>
      {menu && (
        <EarlierAsks chapter={chapter} openId={open?.id ?? null} onClose={() => setMenu(false)} />
      )}

      {!open ? (
        <p className='px-4 py-8 text-center text-[12px] leading-[17px] text-muted-foreground'>
          Select the lines to ask about on the page, such as a joke a few bubbles long, or open an
          earlier ask.
        </p>
      ) : (
        <>
          {lines.error && (
            <p className='mx-3 mb-2 text-[12px] text-destructive'>{errorText(lines.error)}</p>
          )}
          {data &&
            (asked && !changing ? (
              <SetupSummary
                lines={data}
                setup={open.setup}
                readsImages={reads?.reads ?? false}
                onChange={() => setChanging(true)}
              />
            ) : (
              // As tall as it needs, shrinking and scrolling only when the thread would go
              // under about four lines.
              <div className='@container mx-3 mb-2 min-h-16 shrink overflow-y-auto'>
                <SetupCard
                  open={open}
                  lines={data}
                  glossary={send.glossary}
                  readsImages={reads}
                  onDone={asked ? () => setChanging(false) : undefined}
                />
              </div>
            ))}
          <Thread open={open} started={started} />
          {others.length > 0 && started && (
            <SelectionOffer
              count={others.length}
              onAdd={() =>
                setSetup({
                  ...open.setup,
                  lines: [
                    ...open.setup.lines,
                    ...others.map((layer) => ({ layer, rewrite: true })),
                  ],
                })
              }
              onNew={() => newAsk(chapter, selected, send.series_text)}
            />
          )}
          <Composer send={send} model={model} open={open} lines={data} />
        </>
      )}
    </div>
  )
}

/** Every ask of the chapter, newest first: its lines and page, when, its first question and
 * whether it wrote anything. Full width, over the tab. */
function EarlierAsks({
  chapter,
  openId,
  onClose,
}: {
  chapter: string
  openId: string | null
  onClose: () => void
}) {
  const asks = useAsks(true)
  const [failed, setFailed] = useState<string | null>(null)
  // One listener for the menu's life: the canvas's own Escape clears the selection first, which
  // renders the tab again, and a listener swapped then would miss the key.
  const closing = useRef(onClose)
  closing.current = onClose
  useEffect(() => {
    const close = (event: KeyboardEvent) => event.key === 'Escape' && closing.current()
    window.addEventListener('keydown', close)
    return () => window.removeEventListener('keydown', close)
  }, [])
  return (
    <>
      <button
        type='button'
        aria-label='Close Earlier asks'
        className='fixed inset-0 z-10 cursor-default'
        onClick={onClose}
      />
      <div
        role='menu'
        aria-label='Earlier asks'
        className='absolute inset-x-3 top-11 z-20 grid max-h-[60%] gap-0.5 overflow-y-auto rounded-[10px] border border-border bg-popover p-1 shadow-xl'
      >
        <span className='px-2.5 pt-1.5 pb-1 text-[11px] text-muted-foreground'>
          Asks in this chapter
        </span>
        {asks.isPending && <Spinner className='m-2 size-3.5' />}
        {asks.data?.length === 0 && (
          <span className='px-2.5 pb-2 text-[12px] text-muted-foreground'>None yet.</span>
        )}
        {asks.data?.map((ask) => (
          <button
            key={ask.id}
            type='button'
            role='menuitem'
            className={cn(
              'grid gap-0.5 rounded-[7px] px-2.5 py-2 text-left hover:bg-accent',
              ask.id === openId && 'bg-accent',
            )}
            onClick={() => {
              setFailed(null)
              openEarlier(chapter, ask.id)
                .then(onClose)
                .catch((error) => setFailed(errorText(error)))
            }}
          >
            <span className='flex items-baseline gap-2'>
              <span className='flex-1 font-semibold'>{linesOnPages(ask.lines, ask.pages)}</span>
              <span className='text-[11px] text-muted-foreground'>{ago(ask.at)}</span>
            </span>
            {ask.first_question && (
              <span className='truncate text-[12px] text-muted-foreground'>
                {ask.first_question}
              </span>
            )}
            <span
              className={cn(
                'justify-self-start rounded px-1.5 text-[11px]',
                ask.wrote ? 'bg-primary/15 text-primary' : 'bg-muted text-muted-foreground',
              )}
            >
              {ask.wrote ? `wrote version ${ask.wrote}` : 'nothing written'}
            </span>
          </button>
        ))}
        {failed && <span className='px-2.5 pb-2 text-[12px] text-destructive'>{failed}</span>}
      </div>
    </>
  )
}

/** Once the chat starts: what goes out, in a line, and Change. */
function SetupSummary({
  lines,
  setup,
  readsImages,
  onChange,
}: {
  lines: AskLines
  setup: Setup
  /** The model picked reads images, so the page goes with the switch on. */
  readsImages: boolean
  onChange: () => void
}) {
  const rewrite = lines.lines.filter((line) => line.rewrite).length
  const context = lines.lines.length - rewrite
  const parts = [
    `Rewrites ${rewrite === 1 ? 'one line' : `${rewrite} lines`}`,
    context > 0 && `reads ${context === 1 ? 'one' : context} for context`,
  ].filter(Boolean)
  const glossary = lines.glossary.length
  const pages = pagesOf(lines.lines)
  const extras = [
    glossary > 0 && `${glossary} glossary ${glossary === 1 ? 'entry' : 'entries'}`,
    setup.series_text && 'the series text',
    setup.page_image && readsImages && pages.length > 0 && pagesText(pages),
  ].filter((extra): extra is string => Boolean(extra))
  return (
    <div className='mx-3 mb-2 flex shrink-0 items-start gap-2 rounded-[10px] border border-border bg-foreground/[0.03] px-2.5 py-2 text-[12px] leading-[17px]'>
      <span className='flex-1 text-muted-foreground'>
        {parts.join(', ')}
        {extras.length > 0 && `, with ${listed(extras)}`}
      </span>
      <button type='button' className='shrink-0 font-medium text-primary' onClick={onChange}>
        Change
      </button>
    </div>
  )
}

/** What the model gets: the lines in reading order, each to rewrite or for context, the glossary
 * entries that come up in them and the series text. */
function SetupCard({
  open,
  lines,
  glossary,
  readsImages,
  onDone,
}: {
  open: OpenAsk
  lines: AskLines
  glossary: GlossaryEntry[]
  /** Whether the model picked reads images; undefined until its source says. */
  readsImages: ReadsImages | undefined
  onDone?: () => void
}) {
  const setup = open.setup
  const setRole = (layer: EntityId, rewrite: boolean) =>
    setSetup({
      ...setup,
      lines: setup.lines.map((line) => (line.layer === layer ? { ...line, rewrite } : line)),
    })
  const add = (layer: EntityId | null) =>
    layer && setSetup({ ...setup, lines: [...setup.lines, { layer, rewrite: false }] })
  const entries = lines.glossary.flatMap((id) => glossary.filter((entry) => entry.id === id))

  return (
    <div className='grid gap-2 rounded-xl border border-border bg-foreground/[0.03] p-3'>
      <div className='flex items-baseline justify-between gap-2'>
        <span className='font-semibold'>What the model gets</span>
        {onDone && (
          <button type='button' className='text-[12px] font-medium text-primary' onClick={onDone}>
            Done
          </button>
        )}
      </div>
      <span className='text-[12px] leading-[17px] text-muted-foreground'>
        These lines in reading order. It writes new English only for Rewrite; Context lines are
        there so it knows the scene.
      </span>
      <div className='grid overflow-hidden rounded-lg border border-border'>
        {lines.before && (
          <AddLine onClick={() => add(lines.before)} className='border-b'>
            + Add the line before
          </AddLine>
        )}
        {lines.lines.map((line, n) => (
          <div
            key={line.layer}
            className={cn(
              // Narrow, as at 150% scaling, the switch goes under the line so the text keeps
              // its width.
              'grid grid-cols-[30px_minmax(0,1fr)] items-center gap-x-2 gap-y-1.5 px-2 py-1.5 @[24rem]:grid-cols-[30px_minmax(0,1fr)_112px]',
              n > 0 && 'border-t border-border',
              !line.rewrite && 'bg-black/20',
            )}
          >
            <span
              className={cn(
                'text-[12px] tabular-nums',
                line.rewrite ? 'text-primary' : 'text-muted-foreground',
              )}
            >
              {line.id}
            </span>
            <span className='grid min-w-0 text-[12px] leading-4'>
              <span className={cn('break-words', !line.rewrite && 'text-muted-foreground')}>
                {line.english || '(no English yet)'}
              </span>
              <span className='text-[11px] leading-[15px] break-words text-muted-foreground'>
                {line.japanese}
              </span>
            </span>
            <RoleSwitch
              id={line.id}
              rewrite={line.rewrite}
              onChange={(rewrite) => setRole(line.layer, rewrite)}
              className='col-start-2 w-28 @[24rem]:col-start-auto @[24rem]:w-auto'
            />
          </div>
        ))}
        {lines.after && (
          <AddLine onClick={() => add(lines.after)} className='border-t'>
            + Add the line after
          </AddLine>
        )}
      </div>
      <GlossaryList entries={entries} />
      <label className='flex items-center gap-2 text-[12px]'>
        <Switch
          size='sm'
          checked={setup.series_text}
          onCheckedChange={(on) => setSetup({ ...setup, series_text: on })}
        />
        Series summary, translation notes and style rules
      </label>
      <PageSwitch
        pages={pagesOf(lines.lines)}
        on={setup.page_image ?? false}
        readsImages={readsImages}
        onChange={(on) => setSetup({ ...setup, page_image: on })}
      />
    </div>
  )
}

/** The Rewrite lines' pages as images. Greyed out, with the reason, for a model that reads none:
 * a switch left on stays on, and the ask goes without the page until a model that reads images is
 * picked. */
function PageSwitch({
  pages,
  on,
  readsImages,
  onChange,
}: {
  pages: number[]
  on: boolean
  readsImages: ReadsImages | undefined
  onChange: (on: boolean) => void
}) {
  if (pages.length === 0) return null
  const greyed = !readsImages?.reads
  const label = `${capitalized(pagesText(pages))}, as ${pages.length === 1 ? 'an image' : 'images'}`
  return (
    <div className='grid gap-0.5'>
      <label
        className={cn('flex items-center gap-2 text-[12px]', greyed && 'text-muted-foreground')}
      >
        <Switch size='sm' checked={on} disabled={greyed} onCheckedChange={onChange} />
        {label}
      </label>
      {readsImages?.reason && (
        <span className='pl-9 text-[11px] leading-[15px] text-muted-foreground'>
          {readsImages.reason}
        </span>
      )}
    </div>
  )
}

function AddLine({
  onClick,
  className,
  children,
}: {
  onClick: () => void
  className: string
  children: ReactNode
}) {
  return (
    <button
      type='button'
      className={cn(
        'h-6.5 border-dashed border-border px-2.5 text-left text-[12px] text-muted-foreground hover:text-foreground',
        className,
      )}
      onClick={onClick}
    >
      {children}
    </button>
  )
}

function RoleSwitch({
  id,
  rewrite,
  onChange,
  className,
}: {
  id: string
  rewrite: boolean
  onChange: (rewrite: boolean) => void
  className?: string
}) {
  return (
    <span
      role='group'
      aria-label={`${id}: Rewrite or Context`}
      className={cn(
        'grid grid-cols-2 overflow-hidden rounded-md border border-border text-[11px]',
        className,
      )}
    >
      {[
        { value: true, label: 'Rewrite' },
        { value: false, label: 'Context' },
      ].map((option) => (
        <button
          key={option.label}
          type='button'
          aria-pressed={rewrite === option.value}
          className={cn(
            'h-5.5 text-muted-foreground',
            rewrite === option.value &&
              (option.value ? 'bg-primary/20 text-primary' : 'bg-muted text-foreground'),
          )}
          onClick={() => onChange(option.value)}
        >
          {option.label}
        </button>
      ))}
    </span>
  )
}

/** The glossary entries that go out, closable, scrolling past about four. */
function GlossaryList({ entries }: { entries: GlossaryEntry[] }) {
  const [open, setOpen] = useState(true)
  if (entries.length === 0) {
    return (
      <span className='text-[12px] text-muted-foreground'>
        No glossary entry comes up in these lines.
      </span>
    )
  }
  return (
    <div className='grid overflow-hidden rounded-lg border border-border'>
      <button
        type='button'
        aria-expanded={open}
        className='flex h-7.5 items-center gap-1.5 bg-black/20 px-2.5 text-left text-[12px]'
        onClick={() => setOpen(!open)}
      >
        <span className='flex-1'>
          Glossary{' '}
          <span className='text-muted-foreground'>
            · {entries.length} {entries.length === 1 ? 'entry comes' : 'entries come'} up in these
            lines
          </span>
        </span>
        {open ? <ChevronUp className='size-3' /> : <ChevronDown className='size-3' />}
      </button>
      {open && (
        <div className='max-h-[158px] overflow-y-auto text-[12px] leading-4'>
          {entries.map((entry) => (
            <div
              key={entry.id}
              className='grid grid-cols-[minmax(0,1fr)_auto] gap-x-2 gap-y-0.5 border-t border-border px-2.5 py-1.5'
            >
              <span className='break-words'>{entry.english ?? '(no English chosen yet)'}</span>
              <span className='text-[11px] text-muted-foreground'>
                {entry.term ? 'term' : 'character'}
              </span>
              <span className='col-span-2 break-words text-muted-foreground'>{entry.japanese}</span>
            </div>
          ))}
        </div>
      )}
    </div>
  )
}

/** Lines selected on the page that aren't in the ask. */
function SelectionOffer({
  count,
  onAdd,
  onNew,
}: {
  count: number
  onAdd: () => void
  onNew: () => void
}) {
  const lines = count === 1 ? 'this line' : `these ${count} lines`
  return (
    <div className='mx-3 mb-2 grid shrink-0 gap-1.5 rounded-lg border border-primary/25 bg-primary/5 px-2.5 py-2 text-[12px]'>
      <span>
        You selected {count === 1 ? 'a line' : `${count} lines`} on the page that{' '}
        {count === 1 ? "isn't" : "aren't"} in this ask.
      </span>
      <span className='flex flex-wrap gap-1.5'>
        <Button variant='outline' size='sm' className='h-6.5 text-[12px]' onClick={onAdd}>
          Add {lines} to this ask
        </Button>
        <Button variant='outline' size='sm' className='h-6.5 text-[12px]' onClick={onNew}>
          New ask
        </Button>
      </span>
    </div>
  )
}

/** The chat: questions, replies with their versions, and what was written. */
function Thread({ open, started }: { open: OpenAsk; started: boolean }) {
  const running = useAskState((state) => state.started)
  const error = useAskState((state) => state.error)
  const end = useRef<HTMLDivElement>(null)
  useEffect(() => {
    end.current?.scrollIntoView({ block: 'end' })
  }, [open.turns.length, running])

  return (
    <div className='flex min-h-24 flex-1 flex-col gap-3 overflow-y-auto px-3 pt-1 pb-3'>
      <div className='flex-1' />
      {!started && running === null && <Starters />}
      {open.turns.map((turn, n) => (
        <TurnView key={n} turn={turn} index={n} open={open} />
      ))}
      {running !== null && <Running started={running} />}
      {error && <p className='text-[12px] leading-[17px] text-destructive'>{error}</p>}
      <div ref={end} />
    </div>
  )
}

function Starters() {
  return (
    <div className='flex flex-wrap gap-1.5'>
      {STARTERS.map((starter) => (
        <button
          key={starter}
          type='button'
          className='h-7 rounded-full border border-border px-2.5 text-[12px] hover:bg-accent'
          onClick={() => useAskState.setState({ queued: starter })}
        >
          {starter}
        </button>
      ))}
    </div>
  )
}

function Running({ started }: { started: number }) {
  return (
    <div className='flex items-center gap-2 text-[12px] text-muted-foreground tabular-nums'>
      <Spinner className='size-3.5' />
      <span className='flex-1'>Asking… {useElapsed(started)}</span>
      <StopSend />
    </div>
  )
}

function TurnView({ turn, index, open }: { turn: Turn; index: number; open: OpenAsk }) {
  switch (turn.kind) {
    case 'asked':
      return (
        <div className='grid max-w-[85%] justify-items-end gap-1 self-end'>
          <div className='rounded-[12px_12px_4px_12px] bg-primary/20 px-2.5 py-2 break-words whitespace-pre-wrap'>
            {turn.text}
          </div>
          {turn.pages && turn.pages.length > 0 && (
            <span className='flex items-center gap-1 text-[11px] text-muted-foreground'>
              <ImageIcon className='size-3' aria-hidden />
              with {pagesText(turn.pages)}
            </span>
          )}
        </div>
      )
    case 'replied':
      return <Reply turn={turn} index={index} open={open} />
    case 'changed':
      return (
        <span className='text-center text-[11px] text-muted-foreground'>
          What the model gets changed: the next message sends it as it is now.
        </span>
      )
    case 'wrote':
      return (
        <div
          className={cn(
            'flex items-center gap-2 rounded-lg bg-muted px-2.5 py-1.5 text-[12px]',
            turn.undone && 'text-muted-foreground',
          )}
        >
          {!turn.undone && <Check className='size-3.5 shrink-0 text-primary' />}
          <span className='flex-1'>
            {turn.undone ? 'Wrote, then undid,' : 'Wrote'} version {turn.version + 1}
            {turn.edited ? ' as edited' : ''} on {turn.english.map((line) => line.id).join(', ')}
          </span>
          {!turn.undone && (
            <Button
              variant='outline'
              size='sm'
              className='h-6 px-2 text-[12px]'
              onClick={() => void undoWrite(index, turn.revision)}
            >
              Undo
            </Button>
          )}
        </div>
      )
  }
}

type Replied = Extract<Turn, { kind: 'replied' }>

function Reply({ turn, index, open }: { turn: Replied; index: number; open: OpenAsk }) {
  const choices = useSendModels().data
  const name =
    choices?.find((choice) => pickKey(choice.model) === pickKey(turn.model))?.name ??
    turn.model.model
  const seconds =
    turn.seconds < 60 ? `${Math.round(turn.seconds)} s` : `${(turn.seconds / 60).toFixed(1)} min`
  return (
    <div className='grid gap-2'>
      {turn.text && (
        <span className='leading-[19px] break-words whitespace-pre-wrap'>{turn.text}</span>
      )}
      {turn.versions.map((version, n) => (
        <VersionCard
          key={n}
          english={version}
          number={n + 1}
          previewKey={`${open.id}/${index}/${n}`}
          run={turn.run}
          onUse={(english) => writeVersion(index, n, english)}
          onMore={() => useAskState.setState({ queued: `More like version ${n + 1}.` })}
        />
      ))}
      <span className='text-[11px] text-muted-foreground'>
        {name} · {isLocal(turn.model) ? 'free' : dollars(turn.cost_usd, 4)} · {seconds}
        {isLocal(turn.model) ? ' on this PC' : ''}
      </span>
    </div>
  )
}

/** A version: pointing at it previews it on the page and offers Use, Edit and More like this. */
function VersionCard({
  english,
  number,
  previewKey,
  run,
  onUse,
  onMore,
}: {
  english: VersionLine[]
  number: number
  previewKey: string
  run: string
  onUse: (english: VersionLine[]) => Promise<void>
  onMore: () => void
}) {
  const [active, setActive] = useState(false)
  const [editing, setEditing] = useState<string[] | null>(null)
  const [writing, setWriting] = useState(false)
  const busy = useAskState((state) => state.started !== null)
  const show = (lines: VersionLine[]) => {
    setActive(true)
    void preview(previewKey, number, run, lines)
  }
  const hide = () => {
    if (editing) return
    setActive(false)
    endPreview(previewKey)
  }
  useEffect(() => () => endPreview(previewKey), [previewKey])
  const write = async (lines: VersionLine[]) => {
    setWriting(true)
    await onUse(lines)
    setWriting(false)
    setEditing(null)
    setActive(false)
  }
  const edited = editing && english.map((line, n) => ({ ...line, english: editing[n] }))

  return (
    <div
      role='group'
      aria-label={`Version ${number}`}
      tabIndex={0}
      className={cn(
        'grid gap-2 rounded-[10px] border px-2.5 py-2 outline-none',
        active ? 'border-primary bg-primary/10' : 'border-border bg-foreground/[0.03]',
      )}
      onPointerEnter={() => show(english)}
      onPointerLeave={hide}
      onFocus={() => show(english)}
      onBlur={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget)) hide()
      }}
    >
      <span className='flex gap-2'>
        <span className={cn('font-semibold', active ? 'text-primary' : 'text-muted-foreground')}>
          {number}
        </span>
        {editing ? (
          <span className='grid flex-1 gap-1.5'>
            {english.map((line, n) => (
              <label key={line.layer} className='grid gap-0.5'>
                <span className='text-[11px] text-muted-foreground'>{line.id}</span>
                <Textarea
                  value={editing[n]}
                  aria-label={`English for ${line.id}`}
                  className='min-h-8 bg-background px-2 py-1 text-[12px]'
                  onChange={(event) => {
                    const next = editing.map((text, m) => (m === n ? event.target.value : text))
                    setEditing(next)
                    void preview(
                      previewKey,
                      number,
                      run,
                      english.map((line, m) => ({ ...line, english: next[m] })),
                    )
                  }}
                />
              </label>
            ))}
          </span>
        ) : (
          <span className='grid flex-1'>
            {english.map((line) => (
              <span key={line.layer} className='break-words'>
                {line.english}
              </span>
            ))}
          </span>
        )}
      </span>
      {active &&
        (edited ? (
          <span className='flex gap-1.5'>
            <Button
              size='sm'
              className='h-7 text-[12px] font-semibold'
              disabled={writing || edited.some((line) => !line.english.trim())}
              onClick={() => void write(edited)}
            >
              {writing && <Spinner className='size-3' />} Write {english.length}{' '}
              {english.length === 1 ? 'line' : 'lines'}
            </Button>
            <Button
              variant='outline'
              size='sm'
              className='h-7 text-[12px]'
              onClick={() => {
                setEditing(null)
                void preview(previewKey, number, run, english)
              }}
            >
              Cancel
            </Button>
          </span>
        ) : (
          <span className='flex gap-1.5'>
            <Button
              size='sm'
              className='h-7 px-3 text-[12px] font-semibold'
              disabled={writing}
              onClick={() => void write(english)}
            >
              {writing && <Spinner className='size-3' />} Use
            </Button>
            <Button
              variant='outline'
              size='sm'
              className='h-7 text-[12px]'
              onClick={() => setEditing(english.map((line) => line.english))}
            >
              Edit
            </Button>
            <Button
              variant='outline'
              size='sm'
              className='h-7 text-[12px]'
              disabled={busy}
              onClick={onMore}
            >
              More like this
            </Button>
          </span>
        ))}
    </div>
  )
}

/** The question, Ask's model, the next call's estimate, and Ask. A model on this PC that's loaded
 * too short for the call, or that its server wouldn't load for it, is loaded first, as Send loads
 * it. */
function Composer({
  send,
  model,
  open,
  lines,
}: {
  send: ChapterSend
  model: SendModel
  open: OpenAsk
  lines: AskLines | undefined
}) {
  const [text, setText] = useState('')
  const [loading, setLoading] = useState<string | null>(null)
  const running = useAskState((state) => state.started)
  const estimate = useAskEstimate(model, open)
  const capUsd = send.default_cap_usd
  const cost = estimate.data?.estimate.cost_usd
  // A hosted model OpenRouter can't price: it still asks, without an estimate or a cap.
  const unpriced = estimate.data?.estimate.unpriced ?? null
  const pagesUsd = estimate.data?.pages_usd ?? null
  const local = isLocal(model)
  const overCap = !local && cost !== undefined && cost > capUsd
  // A model that thinks first can spend more on it than the reply: a thread is loaded with room
  // to go on, so it isn't loaded again every turn.
  const context = estimate.data ? Math.max(contextFor(estimate.data.estimate), LOCAL_CONTEXT) : null
  const pages = lines ? pagesOf(lines.lines) : []
  const ofIt =
    pagesUsd === null
      ? ''
      : `, ${dollars(pagesUsd, 3)} of it the ${pages.length === 1 ? 'page' : 'pages'}`
  const localState = useLocalModel(model).data
  const server = useLocalServer(model.source).data
  const loadFirst = context !== null && needsLoad(server, localState, context)
  const rewrite = lines?.lines.filter((line) => line.rewrite).length ?? 0
  const ready = running === null && loading !== '' && rewrite > 0 && !overCap

  const ask = async (question: string) => {
    if (!question.trim() || !ready) return
    if (loadFirst && context !== null) {
      setLoading('')
      try {
        await loadLocal(model, context)
      } catch (error) {
        setLoading(errorText(error))
        return
      }
    }
    setLoading(null)
    try {
      await askQuestion(question, capUsd, model)
      setText((now) => (now === question ? '' : now))
    } catch {
      // The thread shows it.
    }
  }
  // A starter or *More like this*, asked with this model and cap.
  const queued = useAskState((state) => state.queued)
  const latest = useRef(ask)
  latest.current = ask
  useEffect(() => {
    if (queued === null) return
    useAskState.setState({ queued: null })
    void latest.current(queued)
  }, [queued])

  const next = estimate.error
    ? `couldn't estimate: ${errorText(estimate.error)}`
    : local
      ? 'free'
      : cost === undefined
        ? 'estimating…'
        : unpriced
          ? 'cost unknown, no cap'
          : overCap
            ? `about ${dollars(cost, 3)}, over the ${dollars(capUsd)} cap`
            : `next about ${dollars(cost, 3)}${ofIt}`

  return (
    <div className='shrink-0 px-3 pb-3'>
      <div className='grid gap-2 rounded-xl border border-border bg-foreground/[0.03] p-2.5'>
        <Textarea
          value={text}
          aria-label='Ask about these lines'
          placeholder={
            open.turns.length
              ? 'Ask, or steer the next versions…'
              : `Ask about ${rewrite === 1 ? 'this line' : `these ${rewrite} lines`}…`
          }
          className='min-h-9 resize-none border-0 bg-transparent px-0.5 py-0.5 text-[13px] shadow-none focus-visible:ring-0'
          onChange={(event) => setText(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === 'Enter' && !event.shiftKey) {
              event.preventDefault()
              void ask(text)
            }
          }}
        />
        <ModelPicker
          model={model}
          onPick={(picked) => useAskState.setState({ model: picked })}
          detail={
            <span
              className={cn(
                overCap && 'text-destructive',
                unpriced && 'text-amber-900 dark:text-amber-200',
              )}
              title={unpriced ?? undefined}
            >
              {' '}
              · {next}
            </span>
          }
        />
        <div className='flex items-center gap-2'>
          <span className='min-w-0 flex-1 text-[12px] leading-[17px] text-muted-foreground'>
            {loading === '' ? (
              `Loading ${model.model}${atContext(server, context)}…`
            ) : loading ? (
              <span className='text-destructive'>Couldn&apos;t load it: {loading}</span>
            ) : local && loadFirst ? (
              `Loads it first${atContext(server, context)}`
            ) : null}
          </span>
          <Button
            className='h-8 px-3.5 text-[13px] font-semibold'
            disabled={!ready || !text.trim()}
            title={overCap ? 'The estimate is over the cap' : undefined}
            onClick={() => void ask(text)}
          >
            {running !== null || loading === '' ? (
              <Spinner className='size-3.5' />
            ) : (
              <Send className='size-3.5' />
            )}
            Ask
          </Button>
        </div>
      </div>
    </div>
  )
}

/** Ask's model, as Send's is chosen, from what Ask's own picker holds. */
function useAskModel(send: ChapterSend): SendModel {
  return useCallModel(
    send,
    useAskState((state) => state.model),
  )
}
