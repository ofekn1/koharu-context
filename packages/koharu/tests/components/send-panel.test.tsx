import { QueryClientProvider } from '@tanstack/react-query'
import { render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, expect, it, vi } from 'vitest'

import { useChapterView } from '@/components/chapter/api'
import { sendChapter, useSendState } from '@/components/chapter/send'
import { SendPanel } from '@/components/chapter/SendPanel'
import { whosWho } from '@/components/chapter/TagFields'
import { FeaturePreferences } from '@/components/preferences/FeaturePreferences'
import { setFeature } from '@/components/preferences/features'
import { projectKey, queryClient } from '@/lib/queries'
import {
  commands,
  type ChapterSend,
  type Estimate,
  type ProjectInfo,
  type SendModel,
} from '@koharu/bridge/protocol'
import { toast } from '@koharu/ui/components/toast'

const project = { name: 'chapter', revision: 1, active_page: 'page-1' } as unknown as ProjectInfo
const model = { source: 'open_router', model: 'a/model', effort: null } as const

const send: ChapterSend = {
  series: 'series',
  chapter: 'ch01',
  blocks: 10,
  sent: 9,
  no_japanese: [],
  reviewed: 8,
  whos_who: 3,
  glossary: [
    {
      id: 'aren',
      japanese: 'アレン',
      english: 'Aren',
      term: false,
      lines: 4,
      always_send: false,
      needed: true,
    },
  ],
  series_text: false,
  unlisted: [{ japanese: 'ガルド', honorific: null, lines: 3 }],
  typed: 0,
  empty: 0,
  runs: [],
  unreadable_runs: [],
  model,
  default_cap_usd: 1,
  runs_folder: '',
}

const estimate: Estimate = {
  calls: 1,
  input_tokens: 1000,
  output_tokens: 500,
  cost_usd: 0.11,
  models: ['a/model'],
  correction: null,
  unpriced: null,
}

function open(
  models: { model: SendModel; name: string }[] = [{ model, name: 'A model' }],
  saved: SendModel | null = null,
  estimated: Estimate = estimate,
) {
  vi.spyOn(commands, 'getProject').mockResolvedValue(project)
  vi.spyOn(commands, 'listSendModels').mockResolvedValue(models)
  vi.spyOn(commands, 'getDefaultSendModel').mockResolvedValue(saved)
  vi.spyOn(commands, 'estimateChapterSend').mockResolvedValue(estimated)
  vi.spyOn(commands, 'getOpenrouterSpend').mockRejectedValue(new Error('offline'))
  queryClient.setQueryData(projectKey, project)
  return render(
    <QueryClientProvider client={queryClient}>
      <SendPanel send={send} />
    </QueryClientProvider>,
  )
}

describe('Send, on one screen', () => {
  it('shows the estimate and the Send button with its lists closed', async () => {
    open()
    expect(await screen.findByRole('button', { name: /Send for about \$0\.11/ })).toBeEnabled()

    // Closed to their counts.
    expect(screen.getByText('1 of 1 go out')).toBeInTheDocument()
    expect(screen.queryByText('Aren')).not.toBeInTheDocument()
    expect(screen.queryByText('ガルド')).not.toBeInTheDocument()
    expect(screen.queryByRole('button', { name: /Re-send/ })).not.toBeInTheDocument()

    await userEvent.click(screen.getByRole('button', { name: /Characters & terms/ }))
    expect(screen.getByText('Aren')).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: /1 name not in/ }))
    expect(screen.getByText('ガルド')).toBeInTheDocument()
  })

  it('says why the last call failed beside what the Send got', () => {
    useSendState.setState({
      sentChapter: 'series/ch01',
      done: {
        run: 'send/1',
        stage1: null,
        stopped: null,
        error: 'Gemini 503: high demand (after 4 tries)',
        cost_usd: 0.01,
        calls: 3,
        translated: 5,
        sent: 9,
        glossary: 1,
      },
    })
    open()
    expect(screen.getByText(/English for 5 of 9 lines/)).toBeInTheDocument()
    expect(screen.getByText(/The last call failed: Gemini 503: high demand/)).toBeInTheDocument()
    useSendState.setState({ sentChapter: null, done: null })
  })

  it('says a Send ended with a failed call as an error, when its step is closed', async () => {
    const done = {
      run: 'send/1',
      stage1: null,
      stopped: null,
      error: null,
      cost_usd: 0.01,
      calls: 3,
      translated: 5,
      sent: 9,
      glossary: 1,
    }
    const add = vi.spyOn(toast, 'add').mockReturnValue('')
    vi.spyOn(commands, 'sendChapter')
      .mockResolvedValueOnce({ ...done, error: 'Gemini 503: high demand' })
      .mockResolvedValueOnce({ ...done, translated: 9 })
    useChapterView.setState({ open: 'review' })
    await sendChapter('series/ch01', 1, model, [])
    expect(add).toHaveBeenLastCalledWith(
      expect.objectContaining({
        type: 'error',
        title: 'Send done, with a failed call',
        description: expect.stringContaining('The last call failed: Gemini 503: high demand.'),
      }),
    )
    await sendChapter('series/ch01', 1, model, [])
    expect(add).toHaveBeenLastCalledWith(
      expect.objectContaining({ type: 'success', title: 'Send done' }),
    )
    useSendState.setState({ sentChapter: null, done: null, run: null })
  })

  it('goes to the unreviewed lines from their warning', async () => {
    useChapterView.setState({ filter: 'all', open: 'send' })
    open()
    await userEvent.click(screen.getByRole('button', { name: 'Show them' }))
    expect(useChapterView.getState().filter).toBe('unreviewed')
    expect(useChapterView.getState().open).toBe('review')
  })

  it("writes who's who to Koharu's saved setting, from its warning and from Settings alike", async () => {
    const saved = vi
      .spyOn(commands, 'saveSendSettings')
      .mockImplementation(async (settings) => settings)
    const estimated = vi.spyOn(commands, 'estimateChapterSend')
    open()
    render(<FeaturePreferences />)
    const tags = screen.getByRole('switch', { name: "Who's who tags" })
    // Off until it's turned on.
    expect(tags).not.toBeChecked()

    // Send's warning: the same setting, and the switch follows it.
    await userEvent.click(await screen.findByRole('button', { name: 'Send them' }))
    expect(saved).toHaveBeenLastCalledWith({ whos_who: true })
    expect(tags).toBeChecked()
    expect(screen.queryByRole('button', { name: 'Send them' })).not.toBeInTheDocument()

    // The window keeps no copy, and passes none: Send reads the setting itself.
    expect(localStorage.getItem('koharu-fork.feature.review.whos-who')).toBeNull()
    expect(estimated).toHaveBeenLastCalledWith(model, ['aren'])
  })

  it('leaves the switch as it was when the setting cannot be saved', async () => {
    vi.spyOn(commands, 'saveSendSettings').mockRejectedValue(new Error('disk full'))
    await expect(setFeature(whosWho, false)).rejects.toThrow('disk full')
    render(<FeaturePreferences />)
    expect(screen.getByRole('switch', { name: "Who's who tags" })).toBeChecked()
  })
})

describe('A model OpenRouter cannot price', () => {
  it('still sends on its key, with the warning and no estimate or cap', async () => {
    const gemini = { source: 'gemini', model: 'gemini-flash-latest', effort: null } as const
    const unpriced =
      "OpenRouter's price list has no gemini-flash-latest, so Koharu can't estimate it or hold it to the cap. What it costs shows in Gemini's console."
    open([{ model: gemini, name: 'Gemini Flash Latest' }], gemini, {
      ...estimate,
      cost_usd: 0,
      models: ['gemini/gemini-flash-latest'],
      unpriced,
    })
    expect(
      await screen.findByRole('button', {
        name: /Send on your Gemini key \(cost unknown, no cap\)/,
      }),
    ).toBeEnabled()
    expect(screen.getByText(unpriced)).toBeInTheDocument()
    expect(screen.getByText('Unknown')).toBeInTheDocument()
    expect(screen.getByText("Doesn't hold this Send: its cost isn't known.")).toBeInTheDocument()
    expect(screen.queryByText(/list price/)).not.toBeInTheDocument()
  })
})

describe('Reasoning off', () => {
  it('is offered only for a model whose source says it can stop reasoning', async () => {
    const asked = vi.spyOn(commands, 'sendModelTurnsOff').mockResolvedValue(true)
    const { unmount } = open()
    await userEvent.click(await screen.findByRole('combobox', { name: 'Reasoning effort' }))
    expect(await screen.findByRole('option', { name: 'off' })).toBeInTheDocument()
    expect(asked).toHaveBeenCalledWith(model)
    unmount()

    queryClient.clear()
    vi.spyOn(commands, 'sendModelTurnsOff').mockResolvedValue(false)
    open()
    await userEvent.click(await screen.findByRole('combobox', { name: 'Reasoning effort' }))
    expect(await screen.findByRole('option', { name: 'low' })).toBeInTheDocument()
    expect(screen.queryByRole('option', { name: 'off' })).not.toBeInTheDocument()
  })
})

describe('The default model', () => {
  const other = { source: 'open_router', model: 'b/other', effort: 'high' } as const
  const models = [
    { model, name: 'A model' },
    { model: other, name: 'Other' },
  ]

  it('starts on the saved default and marks it, and Set as default saves the pick', async () => {
    const saved = vi.spyOn(commands, 'setDefaultSendModel').mockResolvedValue(null)
    open(models, other)
    const picker = await screen.findByRole('combobox', { name: 'Model' })
    await waitFor(() => expect(picker).toHaveTextContent('Other'))
    expect(screen.getByRole('combobox', { name: 'Reasoning effort' })).toHaveTextContent('high')

    // The default is already the pick, so there's nothing to set.
    await userEvent.click(picker)
    expect(await screen.findByRole('option', { name: /^Other/ })).toHaveTextContent(
      'Other · default',
    )
    expect(screen.queryByRole('option', { name: 'Set as default' })).not.toBeInTheDocument()

    await userEvent.click(screen.getByRole('option', { name: 'A model' }))
    await waitFor(() => expect(picker).toHaveTextContent('A model'))
    await userEvent.click(picker)
    await userEvent.click(await screen.findByRole('option', { name: 'Set as default' }))
    expect(saved).toHaveBeenCalledWith(model)
  })

  it("starts on Send's own when the default isn't listed", async () => {
    open([{ model, name: 'A model' }], other)
    const picker = await screen.findByRole('combobox', { name: 'Model' })
    await waitFor(() =>
      expect(queryClient.getQueryData(['cfmt-send-models', 'default'])).toEqual(other),
    )
    expect(picker).toHaveTextContent('A model')
  })
})

describe('Choose models', () => {
  const other = { source: 'open_router', model: 'b/other', effort: null } as const
  const local = { source: 'lm_studio', model: 'qwen', effort: null } as const

  it('lists every model by source with its switch, and the picker follows a switch', async () => {
    const switches = vi.spyOn(commands, 'listModelSwitches').mockResolvedValue({
      switches: [
        { choice: { model, name: 'A model' }, shown: true },
        { choice: { model: other, name: 'Other' }, shown: false },
        { choice: { model: local, name: 'Qwen' }, shown: true },
      ],
      failed: [
        { source: 'claude', error: 'failed to decode claude response' },
        { source: 'lm_studio', error: 'lm-studio request failed' },
      ],
    })
    const saved = vi.spyOn(commands, 'setSendModelShown').mockResolvedValue(null)
    open()
    expect(switches).not.toHaveBeenCalled()

    await userEvent.click(await screen.findByRole('combobox', { name: 'Model' }))
    await userEvent.click(await screen.findByRole('option', { name: 'Choose models…' }))
    const openRouter = await screen.findByRole('region', { name: 'OpenRouter' })
    expect(openRouter).toHaveTextContent('1 of 2 shown')
    expect(screen.getByRole('region', { name: 'Gemini, on your key' })).toHaveTextContent(
      'Add a Gemini key',
    )
    // A list that failed on a key says why instead of asking for the key.
    const claude = screen.getByRole('region', { name: 'Claude, on your key' })
    expect(claude).toHaveTextContent(
      "Claude's model list didn't load: failed to decode claude response",
    )
    expect(claude).not.toHaveTextContent('Add a Claude key')

    // A source folds shut, and stays folded the next time.
    await userEvent.click(screen.getByRole('button', { name: /^OpenRouter/ }))
    expect(screen.queryByRole('switch', { name: 'Show A model' })).not.toBeInTheDocument()
    expect(screen.getByRole('switch', { name: 'Show Qwen' })).toBeInTheDocument()
    await userEvent.keyboard('{Escape}')
    await userEvent.click(await screen.findByRole('combobox', { name: 'Model' }))
    await userEvent.click(await screen.findByRole('option', { name: 'Choose models…' }))
    await screen.findByRole('switch', { name: 'Show Qwen' })
    expect(screen.queryByRole('switch', { name: 'Show A model' })).not.toBeInTheDocument()

    // Search narrows every group, a folded one too.
    await userEvent.type(screen.getByRole('textbox', { name: 'Search models' }), 'oth')
    expect(screen.queryByRole('switch', { name: 'Show A model' })).not.toBeInTheDocument()
    expect(screen.getByRole('region', { name: 'LM Studio, on this PC' })).toHaveTextContent(
      'None match.',
    )

    const listed = vi.spyOn(commands, 'listSendModels')
    listed.mockClear()
    await userEvent.click(screen.getByRole('switch', { name: 'Show Other' }))
    expect(saved).toHaveBeenCalledWith(other, true)
    expect(screen.getByRole('switch', { name: 'Show Other' })).toBeChecked()
    await vi.waitFor(() => expect(listed).toHaveBeenCalled())
  })
})
