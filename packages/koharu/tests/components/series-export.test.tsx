import { QueryClientProvider } from '@tanstack/react-query'
import { act, render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, it, vi } from 'vitest'

import { TitleBar } from '@/components/app/TitleBar'
import { chapterTagsKey } from '@/components/chapter/api'
import { ChapterList } from '@/components/series/ChapterList'
import { pageKey, pagesKey, projectKey, queryClient } from '@/lib/queries'
import { commands, type ChapterState, type ChapterTags } from '@koharu/bridge/protocol'
import { Toaster } from '@koharu/ui/components/toast'
import { TooltipProvider } from '@koharu/ui/components/tooltip'

const revealItemInDir = vi.hoisted(() => vi.fn(async () => undefined))
vi.mock('@tauri-apps/plugin-opener', () => ({ openUrl: vi.fn(), revealItemInDir }))
vi.mock('@tauri-apps/api/window', () => ({
  getCurrentWindow: () => ({
    isMaximized: async () => false,
    onResized: async () => () => undefined,
  }),
}))

const choices = [
  'CBZ · JPEG',
  'CBZ · WebP',
  'CBZ · PNG',
  'JPEG pages',
  'WebP pages',
  'PNG pages',
  'PSD files',
]
const place = 'C:\\Series\\test\\export\\ch01.cbz'

// Each test has a series of its own, since the last choice outlives a test as it does a chapter.
let count = 0
let series = ''

const chapter = (id: string) =>
  ({ id, title: null, step: 'lettered', pages: 2, edited: null }) as unknown as ChapterState

function openChapter(tags?: Partial<ChapterTags>) {
  queryClient.setQueryData(projectKey, {
    name: 'ch01',
    revision: 1,
    active_page: 'page',
    can_undo: false,
    can_redo: false,
  })
  queryClient.setQueryData(pagesKey, [{ id: 'page', label: '1' }])
  queryClient.setQueryData(pageKey, null)
  queryClient.setQueryData([...chapterTagsKey, 'ch01', 1], {
    series: { id: series, title: 'Test', chapter: 'ch01', characters: [] },
    series_error: null,
    pages: [],
    ...tags,
  })
}

const show = (view: React.ReactNode) =>
  render(
    <QueryClientProvider client={queryClient}>
      <TooltipProvider>
        <Toaster>{view}</Toaster>
      </TooltipProvider>
    </QueryClientProvider>,
  )

const list = () => (
  <ChapterList
    series={series}
    chapters={[chapter('ch01'), chapter('ch02')]}
    onRename={() => undefined}
    onDelete={() => undefined}
  />
)

const offered = async () =>
  (await screen.findAllByRole('menuitem'))
    .map((item) => item.textContent)
    .filter((label) => choices.includes(label ?? ''))

describe('exporting a series chapter', () => {
  beforeEach(() => {
    series = `test-${++count}`
    revealItemInDir.mockClear()
    queryClient.removeQueries({ queryKey: chapterTagsKey })
    vi.spyOn(commands, 'exportSeriesChapters').mockImplementation(async (_series, chapters) =>
      chapters.map((id) => ({ chapter: id, path: place, error: null })),
    )
  })

  it('offers the same choices in File → Export as in its row, with the last one checked', async () => {
    const user = userEvent.setup()
    const row = show(list())
    await user.click(screen.getByRole('button', { name: 'Export ch01' }))
    expect(await offered()).toEqual(choices)
    await user.click(screen.getByRole('menuitem', { name: 'CBZ · JPEG' }))
    await waitFor(() =>
      expect(commands.exportSeriesChapters).toHaveBeenCalledWith(series, ['ch01'], 'cbz', 'jpeg'),
    )
    row.unmount()

    openChapter()
    show(<TitleBar />)
    await user.click(screen.getByRole('menuitem', { name: 'File' }))
    await user.hover(await screen.findByRole('menuitem', { name: 'Export Project' }))
    expect(await screen.findByRole('menuitem', { name: 'CBZ · JPEG' })).toHaveAttribute(
      'aria-current',
      'true',
    )
    expect(await offered()).toEqual(choices)

    await user.click(screen.getByRole('menuitem', { name: 'Export as CBZ · JPEG' }))
    await waitFor(() => expect(commands.exportSeriesChapters).toHaveBeenCalledTimes(2))
    expect(commands.exportSeriesChapters).toHaveBeenLastCalledWith(series, ['ch01'], 'cbz', 'jpeg')
  })

  it('exports again in one click, and shows the file in its folder', async () => {
    const user = userEvent.setup()
    localStorage.setItem(`koharu-fork.export.last.${series}`, 'png-webp')
    show(list())
    await user.click(screen.getByRole('button', { name: 'Export ch02' }))
    await waitFor(() =>
      expect(commands.exportSeriesChapters).toHaveBeenCalledWith(series, ['ch02'], 'png', 'webp'),
    )
    await user.click(await screen.findByRole('button', { name: 'Show in folder' }))
    expect(revealItemInDir).toHaveBeenCalledWith([place])
  })

  it('exports as another choice from the arrow, which is then the last one', async () => {
    const user = userEvent.setup()
    localStorage.setItem(`koharu-fork.export.last.${series}`, 'cbz-jpeg')
    show(list())
    await user.click(screen.getByRole('button', { name: 'Export ch01 as…' }))
    await user.click(await screen.findByRole('menuitem', { name: 'PSD files' }))
    await waitFor(() =>
      expect(commands.exportSeriesChapters).toHaveBeenCalledWith(series, ['ch01'], 'psd', 'png'),
    )
    expect(localStorage.getItem(`koharu-fork.export.last.${series}`)).toBe('psd-png')
    expect(await screen.findByTitle('Export ch01 as PSD files')).toBeInTheDocument()
  })

  it('starts one export for two clicks before the button renders disabled', async () => {
    localStorage.setItem(`koharu-fork.export.last.${series}`, 'cbz-jpeg')
    let finish: (() => void) | undefined
    vi.spyOn(commands, 'exportSeriesChapters').mockImplementation(
      () => new Promise((resolve) => (finish = () => resolve([]))),
    )
    show(list())
    const button = screen.getByRole('button', { name: 'Export ch01' })
    act(() => {
      button.click()
      button.click()
    })
    await waitFor(() => expect(button).toBeDisabled())
    expect(commands.exportSeriesChapters).toHaveBeenCalledTimes(1)
    await act(async () => finish?.())
    await waitFor(() => expect(button).toBeEnabled())
  })

  it.each([
    { when: 'the chapter’s tags load', open: () => openChapter(), loading: true },
    {
      when: 'its series.json doesn’t load',
      open: () => openChapter({ series: null, series_error: 'bad JSON' }),
      loading: false,
    },
  ])('keeps File → Export off while $when', async ({ open, loading }) => {
    const user = userEvent.setup()
    open()
    if (loading) {
      queryClient.removeQueries({ queryKey: chapterTagsKey })
      vi.spyOn(commands, 'getChapterTags').mockReturnValue(new Promise(() => undefined))
    }
    show(<TitleBar />)
    await user.click(screen.getByRole('menuitem', { name: 'File' }))
    expect(await screen.findByRole('menuitem', { name: 'Export Project' })).toHaveAttribute(
      'aria-disabled',
      'true',
    )
  })
})
