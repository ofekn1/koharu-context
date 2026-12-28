import { QueryClientProvider } from '@tanstack/react-query'
import { act, render, screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, it, vi } from 'vitest'

import { useAskState } from '@/components/ask/ask'
import { AskTab } from '@/components/ask/AskTab'
import { projectKey, queryClient } from '@/lib/queries'
import { useKoharuStore } from '@/lib/store'
import {
  commands,
  type Ask,
  type AskLines,
  type ChapterSend,
  type EntityId,
  type AskEstimate,
  type ProjectInfo,
  type SendModel,
} from '@koharu/bridge/protocol'

const project = { name: 'chapter', revision: 1, active_page: 'page-1' } as unknown as ProjectInfo
const cloud: SendModel = { source: 'open_router', model: 'a/model', effort: null }
const local: SendModel = { source: 'lm_studio', model: 'qwen', effort: null }
const unsloth: SendModel = { source: 'ollama', model: 'a/gemma-GGUF', effort: null }
const layers = ['layer-1', 'layer-2', 'layer-3'] as EntityId[]

const send = {
  series: 'series',
  chapter: 'ch01',
  glossary: [
    {
      id: 'kero',
      japanese: 'ケロ',
      english: 'Kero',
      term: false,
      lines: 2,
      needed: true,
      always_send: false,
    },
  ],
  series_text: true,
  model: cloud,
  default_cap_usd: 1,
} as unknown as ChapterSend

const lines: AskLines = {
  lines: [
    {
      layer: layers[0],
      id: '7-2',
      page: 7,
      japanese: 'もう帰るの？',
      english: 'Leaving already?',
      rewrite: true,
    },
    {
      layer: layers[1],
      id: '7-3',
      page: 7,
      japanese: 'カエルだけに！',
      english: "Because I'm a frog!",
      rewrite: true,
    },
  ],
  before: layers[2],
  after: null,
  glossary: ['kero'],
}

const estimate: AskEstimate = {
  estimate: {
    calls: 1,
    input_tokens: 1500,
    output_tokens: 600,
    cost_usd: 0.004,
    models: ['a/model'],
    correction: null,
    unpriced: null,
  },
  pages_usd: null,
}

const textOnly = 'OpenRouter lists only text input for this model.'

const version = [
  { layer: layers[0], id: '7-2', english: "You're going?" },
  { layer: layers[1], id: '7-3', english: "Toad-ally. I'm off!" },
]

const replied: Ask = {
  id: '20261119-120000',
  series: 'series',
  chapter: 'ch01',
  setup: {
    lines: [
      { layer: layers[0], rewrite: true },
      { layer: layers[1], rewrite: true },
    ],
    series_text: true,
  },
  turns: [
    { kind: 'asked', text: 'What does this play on?', at: '2026-11-19T12:00:00Z' },
    {
      kind: 'replied',
      text: 'It plays on two words that sound the same.',
      versions: [version],
      raw: '',
      model: cloud,
      run: 'ask/20261119-120000',
      cost_usd: 0.0031,
      seconds: 4,
      at: '2026-11-19T12:00:04Z',
    },
  ],
}

function open(
  models: { model: SendModel; name: string }[] = [{ model: cloud, name: 'A model' }],
  saved: SendModel | null = null,
) {
  vi.spyOn(commands, 'getProject').mockResolvedValue(project)
  vi.spyOn(commands, 'getChapterSend').mockResolvedValue(send)
  vi.spyOn(commands, 'listSendModels').mockResolvedValue(models)
  vi.spyOn(commands, 'getDefaultSendModel').mockResolvedValue(saved)
  vi.spyOn(commands, 'getAskLines').mockResolvedValue(lines)
  vi.spyOn(commands, 'estimateAsk').mockResolvedValue(estimate)
  vi.spyOn(commands, 'sendModelReadsImages').mockResolvedValue({ reads: false, reason: textOnly })
  vi.spyOn(commands, 'previewVersion').mockResolvedValue([])
  vi.spyOn(commands, 'sendModelTurnsOff').mockResolvedValue(false)
  vi.spyOn(commands, 'getLocalServer').mockImplementation(async (source) =>
    source === 'lm_studio' ? 'lm_studio' : 'unsloth',
  )
  queryClient.setQueryData(projectKey, project)
  return render(
    <QueryClientProvider client={queryClient}>
      <AskTab />
    </QueryClientProvider>,
  )
}

beforeEach(() => {
  queryClient.clear()
  useAskState.setState({
    shown: true,
    model: null,
    open: null,
    started: null,
    error: null,
    preview: null,
    queued: null,
  })
  useKoharuStore.setState({ selectedLayers: layers.slice(0, 2) })
})

describe('Ask', () => {
  it('starts from the selection with what the model gets, and asks from a starter', async () => {
    const asked = vi.spyOn(commands, 'ask').mockResolvedValue(replied)
    open()

    expect(await screen.findByText('2 lines on page 7')).toBeInTheDocument()
    expect(screen.getByText('Leaving already?')).toBeInTheDocument()
    expect(screen.getByText('もう帰るの？')).toBeInTheDocument()
    expect(screen.getByText(/1 entry comes up in these lines/)).toBeInTheDocument()
    expect(screen.getByText('Kero')).toBeInTheDocument()
    expect(screen.getByRole('switch', { name: /Series summary/ })).toBeChecked()
    // The model picked reads no images: the page switch is greyed out, with why.
    expect(screen.getByRole('switch', { name: 'Page 7, as an image' })).toHaveAttribute(
      'aria-disabled',
      'true',
    )
    expect(screen.getByText(textOnly)).toBeInTheDocument()

    // A line goes to Context, and the line before joins as context.
    const row = screen.getByRole('group', { name: '7-3: Rewrite or Context' })
    await userEvent.click(within(row).getByRole('button', { name: 'Context' }))
    expect(useAskState.getState().open?.setup.lines[1]).toEqual({
      layer: layers[1],
      rewrite: false,
    })
    await userEvent.click(screen.getByRole('button', { name: '+ Add the line before' }))
    expect(useAskState.getState().open?.setup.lines[2]).toEqual({
      layer: layers[2],
      rewrite: false,
    })

    expect(await screen.findByText(/next about \$0\.004/)).toBeInTheDocument()
    const setup = useAskState.getState().open?.setup
    await userEvent.click(screen.getByRole('button', { name: 'What does this play on?' }))
    await vi.waitFor(() =>
      expect(asked).toHaveBeenCalledWith(1, cloud, setup, null, 'What does this play on?'),
    )
    expect(await screen.findByText(/two words that sound the same/)).toBeInTheDocument()
    // Started, the setup is one line with Change.
    expect(screen.getByRole('button', { name: 'Change' })).toBeInTheDocument()
    expect(screen.queryByText('What the model gets')).not.toBeInTheDocument()
    expect(screen.getByText(/A model · \$0\.0031 · 4 s/)).toBeInTheDocument()
  })

  it('sends the page with the switch on, says what it costs, and marks the question', async () => {
    const asked = vi.spyOn(commands, 'ask').mockResolvedValue({
      ...replied,
      setup: { ...replied.setup, page_image: true },
      turns: replied.turns.map((turn) => (turn.kind === 'asked' ? { ...turn, pages: [7] } : turn)),
    })
    open()
    vi.spyOn(commands, 'sendModelReadsImages').mockResolvedValue({ reads: true, reason: null })
    vi.spyOn(commands, 'estimateAsk').mockImplementation(async (_model, setup) =>
      setup.page_image
        ? { estimate: { ...estimate.estimate, cost_usd: 0.009 }, pages_usd: 0.005 }
        : estimate,
    )

    const page = await screen.findByRole('switch', { name: 'Page 7, as an image' })
    await vi.waitFor(() => expect(page).not.toHaveAttribute('aria-disabled', 'true'))
    expect(page).not.toBeChecked()
    await userEvent.click(page)
    expect(useAskState.getState().open?.setup.page_image).toBe(true)
    expect(
      await screen.findByText(/next about \$0\.009, \$0\.005 of it the page/),
    ).toBeInTheDocument()

    await userEvent.click(screen.getByRole('button', { name: 'What does this play on?' }))
    await vi.waitFor(() =>
      expect(asked).toHaveBeenCalledWith(
        1,
        cloud,
        expect.objectContaining({ page_image: true }),
        null,
        'What does this play on?',
      ),
    )
    expect(await screen.findByText('with page 7')).toBeInTheDocument()
    expect(
      screen.getByText(/with 1 glossary entry, the series text and page 7/),
    ).toBeInTheDocument()
  })

  it('previews a version while pointed at, writes it with Use, and takes it back with Undo', async () => {
    useAskState.setState({
      open: { chapter: 'series/ch01', id: replied.id, setup: replied.setup, turns: replied.turns },
    })
    const wrote: Ask = {
      ...replied,
      turns: [
        ...replied.turns,
        {
          kind: 'wrote',
          reply: 1,
          version: 0,
          edited: false,
          english: version,
          revision: 42,
          undone: false,
          at: '2026-11-19T12:01:00Z',
        },
      ],
    }
    const used = vi.spyOn(commands, 'useVersion').mockResolvedValue({
      ask: wrote,
      done: { written: 2, revision: 42, typed: 0, agent: 0, stale: 0 },
    })
    const reverted = vi.spyOn(commands, 'revert').mockResolvedValue({ kind: 'done' })
    const undone = vi.spyOn(commands, 'setAskUndone').mockResolvedValue({
      ...wrote,
      turns: wrote.turns.map((turn) => (turn.kind === 'wrote' ? { ...turn, undone: true } : turn)),
    })
    open()

    const card = await screen.findByRole('group', { name: 'Version 1' })
    await userEvent.hover(card)
    expect(commands.previewVersion).toHaveBeenCalledWith('ask/20261119-120000', version)

    // Edit opens a field a line, and writes what was typed.
    await userEvent.click(within(card).getByRole('button', { name: 'Edit' }))
    const field = within(card).getByRole('textbox', { name: 'English for 7-3' })
    await userEvent.clear(field)
    await userEvent.type(field, 'Hop it!')
    await userEvent.click(within(card).getByRole('button', { name: 'Write 2 lines' }))
    expect(used).toHaveBeenCalledWith(replied.id, 1, 0, [
      version[0],
      { ...version[1], english: 'Hop it!' },
    ])
    expect(await screen.findByText(/Wrote version 1/)).toBeInTheDocument()

    await userEvent.click(screen.getByRole('button', { name: 'Undo' }))
    expect(reverted).toHaveBeenCalledWith(42)
    expect(undone).toHaveBeenCalledWith(replied.id, 2)
    expect(await screen.findByText(/Wrote, then undid, version 1/)).toBeInTheDocument()
  })

  it('lists the earlier asks and opens one', async () => {
    useKoharuStore.setState({ selectedLayers: [] })
    vi.spyOn(commands, 'listAsks').mockResolvedValue([
      {
        id: replied.id,
        lines: 2,
        pages: [7],
        at: new Date().toISOString(),
        first_question: 'What does this play on?',
        wrote: 1,
      },
    ])
    const opened = vi.spyOn(commands, 'openAsk').mockResolvedValue(replied)
    open()

    await userEvent.click(await screen.findByRole('button', { name: /Earlier asks/ }))
    const menu = screen.getByRole('menu', { name: 'Earlier asks' })
    expect(await within(menu).findByText('wrote version 1')).toBeInTheDocument()
    await userEvent.click(within(menu).getByRole('menuitem', { name: /2 lines on page 7/ }))
    expect(opened).toHaveBeenCalledWith(replied.id)
    expect(await screen.findByText(/two words that sound the same/)).toBeInTheDocument()
  })

  it("starts on the default Send's picker saved, a model on this PC too", async () => {
    vi.spyOn(commands, 'getLocalModel').mockResolvedValue({ loaded: true, context_length: 32768 })
    open(
      [
        { model: cloud, name: 'A model' },
        { model: local, name: 'Qwen' },
      ],
      local,
    )
    const picker = await screen.findByRole('combobox', { name: 'Model' })
    await vi.waitFor(() => expect(picker).toHaveTextContent('Qwen'))
  })

  it('loads a model on this PC first when it is loaded too short', async () => {
    useAskState.setState({ model: local })
    vi.spyOn(commands, 'getLocalModel').mockResolvedValue({ loaded: false, context_length: null })
    const loaded = vi
      .spyOn(commands, 'loadLocalModel')
      .mockResolvedValue({ loaded: true, context_length: 16384 })
    const asked = vi.spyOn(commands, 'ask').mockResolvedValue(replied)
    open([{ model: local, name: 'Qwen' }])

    expect(await screen.findByText(/on this PC, through LM Studio/)).toHaveTextContent(
      'on this PC, through LM Studio · free',
    )
    expect(await screen.findByText('Loads it first at 16,384 tokens')).toBeInTheDocument()
    await userEvent.type(screen.getByRole('textbox', { name: 'Ask about these lines' }), 'Why?')
    await act(() => userEvent.keyboard('{Enter}'))
    expect(loaded).toHaveBeenCalledWith(local, 16384)
    await vi.waitFor(() =>
      expect(asked).toHaveBeenCalledWith(1, local, expect.anything(), null, 'Why?'),
    )
  })

  it('loads an Unsloth Studio model first, since a call would not', async () => {
    useAskState.setState({ model: unsloth })
    vi.spyOn(commands, 'getLocalModel').mockResolvedValue({ loaded: false, context_length: null })
    const loaded = vi
      .spyOn(commands, 'loadLocalModel')
      .mockResolvedValue({ loaded: true, context_length: 8192 })
    const asked = vi.spyOn(commands, 'ask').mockResolvedValue(replied)
    open([{ model: unsloth, name: 'Gemma' }])

    // At its own context, so none is named.
    expect(await screen.findByText('Loads it first')).toBeInTheDocument()
    await userEvent.type(screen.getByRole('textbox', { name: 'Ask about these lines' }), 'Why?')
    await act(() => userEvent.keyboard('{Enter}'))
    expect(loaded).toHaveBeenCalled()
    await vi.waitFor(() =>
      expect(asked).toHaveBeenCalledWith(1, unsloth, expect.anything(), null, 'Why?'),
    )
  })

  it('asks again whether a model reads images once it loads', async () => {
    useAskState.setState({ model: unsloth })
    let loaded = false
    vi.spyOn(commands, 'getLocalModel').mockImplementation(async () => ({
      loaded,
      context_length: loaded ? 8192 : null,
    }))
    open([{ model: unsloth, name: 'Gemma' }])
    vi.spyOn(commands, 'sendModelReadsImages').mockImplementation(async () =>
      loaded ? { reads: true, reason: null } : { reads: false, reason: 'Load it first.' },
    )

    const page = await screen.findByRole('switch', { name: 'Page 7, as an image' })
    await vi.waitFor(() => expect(screen.getByText('Load it first.')).toBeInTheDocument())
    expect(page).toHaveAttribute('aria-disabled', 'true')
    // Loaded in the Chapter tab, while this one stays mounted.
    loaded = true
    await act(() => queryClient.refetchQueries({ queryKey: ['cfmt-local-model'] }))
    await vi.waitFor(() => expect(page).not.toHaveAttribute('aria-disabled', 'true'))
  })

  it('folds the setup while a first ask runs, allows Change, and folds again after a failed retry', async () => {
    let failFirst: ((error: Error) => void) | undefined
    let finishSecond: ((ask: Ask) => void) | undefined
    const asked = vi
      .spyOn(commands, 'ask')
      .mockImplementationOnce(
        () =>
          new Promise<Ask>((_resolve, reject) => {
            failFirst = reject
          }),
      )
      .mockImplementationOnce(
        () =>
          new Promise<Ask>((resolve) => {
            finishSecond = resolve
          }),
      )
    open()

    expect(await screen.findByText('What the model gets')).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: 'What does this play on?' }))

    // Folded as soon as the ask starts, before a reply comes back.
    expect(await screen.findByText(/Asking…/)).toBeInTheDocument()
    expect(screen.queryByText('What the model gets')).not.toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Change' })).toBeInTheDocument()

    // Change opens the card with Done during the running ask, and Done folds it again.
    await userEvent.click(screen.getByRole('button', { name: 'Change' }))
    expect(screen.getByText('What the model gets')).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: 'Done' }))
    expect(screen.queryByText('What the model gets')).not.toBeInTheDocument()

    // Re-open Change, then fail the first ask: Done goes away and Change does not stick on retry.
    await userEvent.click(screen.getByRole('button', { name: 'Change' }))
    expect(screen.getByRole('button', { name: 'Done' })).toBeInTheDocument()
    await act(async () => {
      failFirst?.(new Error('network down'))
      await Promise.resolve()
    })
    expect(await screen.findByText('network down')).toBeInTheDocument()
    expect(screen.getByText('What the model gets')).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'Done' })).not.toBeInTheDocument()

    // Retrying folds the setup again while running and keeps it folded once the reply lands.
    await userEvent.click(screen.getByRole('button', { name: 'What does this play on?' }))
    await vi.waitFor(() => expect(asked).toHaveBeenCalledTimes(2))
    expect(await screen.findByText(/Asking…/)).toBeInTheDocument()
    expect(screen.queryByText('What the model gets')).not.toBeInTheDocument()

    await act(async () => {
      finishSecond?.(replied)
      await Promise.resolve()
    })
    expect(await screen.findByText(/two words that sound the same/)).toBeInTheDocument()
    expect(screen.queryByText('What the model gets')).not.toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Change' })).toBeInTheDocument()
  })
})
