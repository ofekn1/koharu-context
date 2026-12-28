import { QueryClientProvider } from '@tanstack/react-query'
import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, expect, it, vi } from 'vitest'

import { chapterTagsKey, useChapterView } from '@/components/chapter/api'
import { ChapterTab } from '@/components/chapter/ChapterTab'
import { chapterSendKey, sendChapter, useSendState } from '@/components/chapter/send'
import { projectKey, queryClient } from '@/lib/queries'
import {
  commands,
  type ChapterSend,
  type ChapterTags,
  type ProjectInfo,
  type SendDone,
} from '@koharu/bridge/protocol'
import { toast } from '@koharu/ui/components/toast'

const project = { name: 'chapter', revision: 1, active_page: 'page-1' } as unknown as ProjectInfo
const model = { source: 'open_router', model: 'a/model', effort: null } as const

const chapter = {
  series: { id: 'series', title: 'A series', chapter: 'ch01', characters: [] },
  series_error: null,
  pages: [{ page: 'page-1', label: '001.jpg', blocks: [] }],
} as unknown as ChapterTags

const send = {
  series: 'series',
  chapter: 'ch01',
  blocks: 10,
  sent: 9,
  reviewed: 8,
  whos_who: 0,
  glossary: [],
  series_text: false,
  no_japanese: [],
  unlisted: [{ japanese: 'word', honorific: null, lines: 3 }],
  runs: [
    { run: 'run-2', variant: 'send', created_at: '2026-11-01T10:00:00Z', held: 0, cost_usd: 0.1 },
    { run: 'run-1', variant: 'send', created_at: '2026-10-01T10:00:00Z', held: 9, cost_usd: 0.1 },
  ],
  unreadable_runs: [],
  model,
  default_cap_usd: 1,
} as unknown as ChapterSend

function open() {
  vi.spyOn(commands, 'getProject').mockResolvedValue(project)
  vi.spyOn(commands, 'getChapterTags').mockResolvedValue(chapter)
  vi.spyOn(commands, 'getChapterSend').mockResolvedValue(send)
  vi.spyOn(commands, 'chapterHistory').mockResolvedValue({
    start: 1,
    head: 1,
    entries: [],
    more: false,
  })
  queryClient.setQueryData(projectKey, project)
  queryClient.setQueryData([...chapterTagsKey, project.name, project.revision], chapter)
  queryClient.setQueryData([...chapterSendKey, project.name, project.revision], send)
  return render(
    <QueryClientProvider client={queryClient}>
      <ChapterTab />
    </QueryClientProvider>,
  )
}

describe('The Chapter tab, with a step closed', () => {
  it("shows a running Send and its Stop on Send's closed row", async () => {
    useChapterView.setState({ open: 'review', history: false })
    useSendState.setState({ started: Date.now(), sentChapter: 'series/ch01' })
    const stop = vi.spyOn(commands, 'stopSend').mockResolvedValue(undefined as never)
    open()

    expect(screen.getByText(/Sending · 0:0\d so far/)).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: 'Stop' }))
    expect(stop).toHaveBeenCalled()
    // Stop didn't open Send: Review is still the open step.
    expect(useChapterView.getState().open).toBe('review')
    useSendState.setState({ started: null })
  })

  it('counts the warnings that wait, and says the newest Send is not written', () => {
    useChapterView.setState({ open: 'review', history: false })
    open()
    // Words not listed, and lines not reviewed.
    expect(screen.getByTitle('2 warnings')).toHaveTextContent('! 2')
    expect(screen.getByText("! The newest Send isn't written yet")).toBeInTheDocument()
  })

  it('says a Send failed', () => {
    useChapterView.setState({ open: 'review', history: false })
    useSendState.setState({ sentChapter: 'series/ch01', error: 'no key' })
    open()
    expect(screen.getByText('Send failed')).toHaveAttribute('title', 'no key')
    useSendState.setState({ error: null })
  })

  it('opens the History beside the open step', async () => {
    useChapterView.setState({ open: 'review', history: false })
    open()
    await userEvent.click(screen.getByRole('button', { name: /History/ }))

    expect(useChapterView.getState()).toMatchObject({ open: 'review', history: true })
    expect(screen.getByText('001.jpg')).toBeInTheDocument()
    expect(await screen.findByText(/Nothing changed since the history started/)).toBeInTheDocument()
  })
})

describe('A Send that ends', () => {
  const done = { run: 'run-3', translated: 9, sent: 9, stopped: null } as unknown as SendDone

  it('says so in a toast when Send is not the open step, and only then', async () => {
    const said = vi.spyOn(toast, 'add')
    vi.spyOn(commands, 'sendChapter').mockResolvedValue(done)
    vi.spyOn(commands, 'getOpenrouterSpend').mockRejectedValue(new Error('offline'))
    vi.spyOn(commands, 'getChapterSend').mockResolvedValue(send)

    useChapterView.setState({ open: 'send' })
    await sendChapter('series/ch01', 1, model, [])
    expect(said).not.toHaveBeenCalled()

    useChapterView.setState({ open: 'review' })
    await sendChapter('series/ch01', 1, model, [])
    expect(said).toHaveBeenCalledWith(expect.objectContaining({ title: 'Send done' }))
  })

  it('shows a failure once, with no general error toast', async () => {
    const said = vi.spyOn(toast, 'add')
    vi.spyOn(commands, 'sendChapter').mockRejectedValue(new Error('no key'))
    useChapterView.setState({ open: 'send' })
    await sendChapter('series/ch01', 1, model, [])
    expect(useSendState.getState().error).toBe('no key')
    expect(said).not.toHaveBeenCalled()
  })
})
