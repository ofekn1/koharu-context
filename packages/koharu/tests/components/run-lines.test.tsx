import { QueryClientProvider } from '@tanstack/react-query'
import { act, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { expect, it, vi } from 'vitest'

import { chapterTagsKey } from '@/components/chapter/api'
import { RunsPanel } from '@/components/chapter/RunsPanel'
import { useSendState } from '@/components/chapter/send'
import { projectKey, queryClient } from '@/lib/queries'
import { useKoharuStore } from '@/lib/store'
import {
  commands,
  type Block,
  type ChapterSend,
  type ChapterTags,
  type ProjectInfo,
  type Tags,
  type WriteLine,
  type WritePlan,
} from '@koharu/bridge/protocol'

const project = { name: 'chapter', revision: 1, active_page: 'page-1' } as unknown as ProjectInfo

const block = (
  layer: string,
  source: string,
  translation: string | null,
  tags: Partial<Tags> = {},
) =>
  ({
    layer,
    page: 'page-1',
    source,
    translation,
    tags: { block_type: 'dialogue', translate: true, ...tags },
  }) as unknown as Block

const line = (layer: string, text: string, more: Partial<WriteLine> = {}) =>
  ({ layer, page: 1, kind: 'english', text, held: null, sent: null, ...more }) as WriteLine

const chapter = {
  series: null,
  series_error: null,
  pages: [
    {
      page: 'page-1',
      label: '001.jpg',
      blocks: [
        block('replaced', '一', 'Draft'),
        block('typed', '二', 'Mine'),
        block('stale', '三', 'Old'),
        block('same', '四', 'Held'),
        block('missing', '五', 'Kept'),
        block('cleared', '六', 'Noise', { block_type: 'not_text' }),
        block('empty', '七', null),
        block('unread', '', null),
        block('agent', '八', 'Agent line'),
        block('as-is', 'OK', 'Okay', { translate: false }),
      ],
    },
  ],
} as unknown as ChapterTags

const plan: WritePlan = {
  write: [
    line('replaced', 'New'),
    line('empty', 'First'),
    line('cleared', '', { kind: 'clear' }),
    line('as-is', 'OK', { kind: 'as_is' }),
  ],
  typed: [line('typed', 'Theirs')],
  agent: [line('agent', 'Run line')],
  stale: [line('stale', 'For the old', { sent: '参' })],
  unchecked: 0,
  unchanged: 1,
  no_translation: ['missing'],
  no_japanese: [{ layer: 'unread', page: 1 }],
}

const run = (id: string, created_at: string) => ({
  run: id,
  variant: 'send',
  created_at,
  translated: 5,
  blocks: 6,
  held: 1,
  cost_usd: 0.1,
  glossary: null,
})

const send = {
  typed: 1,
  empty: 0,
  runs: [run('send/2', '2026-12-25T11:00:00Z'), run('send/1', '2026-12-25T10:00:00Z')],
  unreadable_runs: [],
  runs_folder: '',
} as unknown as ChapterSend

function open(tags: Promise<ChapterTags> = Promise.resolve(chapter)) {
  useSendState.setState({ run: 'send/1', overwrite: [], readTo: null })
  vi.spyOn(commands, 'getProject').mockResolvedValue(project)
  vi.spyOn(commands, 'getChapterTags').mockReturnValue(tags)
  vi.spyOn(commands, 'planChapterWrite').mockResolvedValue(plan)
  queryClient.setQueryData(projectKey, project)
  return render(
    <QueryClientProvider client={queryClient}>
      <RunsPanel send={send} />
    </QueryClientProvider>,
  )
}

it("reads a run's lines beside what Koharu holds, writing nothing, and goes to one", async () => {
  const write = vi.spyOn(commands, 'writeChapterRun')
  open()

  await userEvent.click(await screen.findByRole('button', { name: 'Read its lines' }))
  const dialog = await screen.findByRole('dialog', { name: /line by line/ })
  const cells = [...dialog.querySelectorAll('[data-line]')].map((row) =>
    within(row as HTMLElement)
      .getAllByRole('cell')
      .slice(1)
      .map((cell) => cell.textContent),
  )
  expect(cells).toEqual([
    ['一', 'New', 'Draft'],
    ['二', 'Theirs', 'MineTyped by you'],
    ['三Sent as: 参', 'For the old', 'Old'],
    ['四', 'Held', 'Same'],
    ['五', 'No English in this run', 'Kept'],
    ['六', 'Cleared (not_text)', 'Noise'],
    ['七', 'First', 'Nothing yet'],
    ['—', 'Nothing: no Japanese', 'Nothing yet'],
    ['八', 'Run line', 'Agent lineWritten by an agent'],
    ['OK', 'OKAs it is (Translate off)', 'Okay'],
  ])
  expect(within(dialog).queryByRole('checkbox')).not.toBeInTheDocument()

  await userEvent.click(within(dialog).getByRole('button', { name: 'Go to page 1, line 3' }))
  await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument())
  expect(useKoharuStore.getState().selectedLayers).toEqual(['stale'])
  expect(useSendState.getState().overwrite).toEqual([])
  expect(write).not.toHaveBeenCalled()

  // Opened again, it carries on from that line.
  await userEvent.click(screen.getByRole('button', { name: 'Read its lines' }))
  await waitFor(() =>
    expect(screen.getByRole('button', { name: 'Go to page 1, line 3' })).toHaveFocus(),
  )
})

it('closes when the run changes under it, and forgets the line left on the other run', async () => {
  open()
  await userEvent.click(await screen.findByRole('button', { name: 'Read its lines' }))
  await screen.findByRole('dialog')
  useSendState.setState({ readTo: 'stale' })

  // A Send that ends while another run is read picks its own run.
  act(() => useSendState.getState().setRun('send/2'))
  await waitFor(() => expect(commands.planChapterWrite).toHaveBeenLastCalledWith('send/2'))
  await screen.findByRole('button', { name: 'Read its lines' })
  await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument())
  expect(useSendState.getState().readTo).toBeNull()
})

it("waits for the plan's own revision of the lines", async () => {
  // The last revision's lines are what the query shows until this one's are read.
  const before = { ...project, revision: 0 } as ProjectInfo
  const reading = Promise.withResolvers<ChapterTags>()
  open(reading.promise)
  act(() => {
    queryClient.setQueryData([...chapterTagsKey, project.name, 0], chapter)
    queryClient.setQueryData(projectKey, before)
  })
  await userEvent.click(await screen.findByRole('button', { name: 'Read its lines' }))
  await screen.findByRole('dialog')

  act(() => void queryClient.setQueryData(projectKey, project))
  await screen.findByRole('button', { name: 'Read its lines' })
  await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument())

  await act(async () => reading.resolve(chapter))
  expect(await screen.findByRole('dialog')).toBeInTheDocument()
})
