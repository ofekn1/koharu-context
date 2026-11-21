import { QueryClientProvider } from '@tanstack/react-query'
import { act, fireEvent, render, screen, within } from '@testing-library/react'
import { describe, expect, it, vi } from 'vitest'

import { chapterTagsKey, step, useChapterView, useHoveredLine } from '@/components/chapter/api'
import { ChapterTab } from '@/components/chapter/ChapterTab'
import { steppingBar } from '@/components/chapter/Stepping'
import { TagFields } from '@/components/chapter/TagFields'
import { setFeature } from '@/components/preferences/features'
import { projectKey, queryClient } from '@/lib/queries'
import { useKoharuStore } from '@/lib/store'
import { commands, type Block, type ChapterTags, type ProjectInfo } from '@koharu/bridge/protocol'

const project = { name: 'chapter', revision: 1, active_page: 'page-1' } as unknown as ProjectInfo

function block(layer: string, page: string, flagged: boolean): Block {
  return {
    layer,
    page,
    source: 'テスト',
    translation: 'Test',
    tagged: true,
    tags: { reviewed: true, block_type: 'dialogue', translate: true, addressee: [], refers_to: [] },
    flags: [],
    line_flags: flagged ? [{ check: 'agent', note: 'look' }] : [],
  } as unknown as Block
}

const chapter = {
  series: null,
  series_error: null,
  pages: [
    {
      page: 'page-1',
      label: '001.jpg',
      blocks: [block('plain', 'page-1', false), block('flagged', 'page-1', true)],
    },
    { page: 'page-2', label: '002.jpg', blocks: [block('other', 'page-2', false)] },
  ],
} as unknown as ChapterTags

function open(ui: React.ReactNode, tags: ChapterTags = chapter) {
  vi.spyOn(commands, 'getProject').mockResolvedValue(project)
  vi.spyOn(commands, 'getChapterTags').mockResolvedValue(tags)
  queryClient.setQueryData(projectKey, project)
  queryClient.setQueryData([...chapterTagsKey, project.name, project.revision], tags)
  return render(<QueryClientProvider client={queryClient}>{ui}</QueryClientProvider>)
}

describe('Review, with the line in Properties', () => {
  it('steps with nothing selected, through the lines the filter shows', () => {
    useChapterView.setState({ filter: 'flagged', flagKind: null, open: 'review' })
    open(<ChapterTab />)
    expect(useKoharuStore.getState().selectedLayers).toEqual([])

    fireEvent.keyDown(window, { key: 'ArrowDown' })
    expect(useKoharuStore.getState().selectedLayers).toEqual(['flagged'])
  })

  it('lists only the pages with a line the filter shows, with the selected line open', () => {
    useChapterView.setState({ filter: 'flagged', flagKind: null, open: 'review' })
    useKoharuStore.setState({ selectedLayers: ['flagged'] })
    open(<ChapterTab />)

    expect(screen.getByText('001.jpg')).toBeInTheDocument()
    expect(screen.queryByText('002.jpg')).not.toBeInTheDocument()
    expect(screen.getByRole('textbox', { name: 'Japanese' })).toHaveValue('テスト')
    expect(document.querySelector('[data-line="plain"]')).toBeNull()
  })

  it('shows the filter stepping follows in the tags form, and goes back to All from there', async () => {
    useChapterView.setState({ filter: 'flagged', flagKind: 'agent', nowhere: null })
    await setFeature(steppingBar, true)
    try {
      open(<TagFields layer='flagged' />)
      expect(screen.getByRole('combobox', { name: 'Lines ↑↓ step through' })).toHaveTextContent(
        'Flagged · Agent',
      )

      fireEvent.click(screen.getByRole('button', { name: 'Show all' }))
      expect(useChapterView.getState().filter).toBe('all')
      expect(screen.getByRole('combobox', { name: 'Lines ↑↓ step through' })).toHaveTextContent(
        'All',
      )
      expect(screen.queryByRole('button', { name: 'Show all' })).not.toBeInTheDocument()
    } finally {
      await setFeature(steppingBar, false)
    }
  })

  it('steps on ↑/↓ from a closed dropdown, and leaves them to it while open', async () => {
    useChapterView.setState({ filter: 'all', flagKind: null, nowhere: null, open: 'review' })
    useKoharuStore.setState({ selectedLayers: ['plain'] })
    open(
      <>
        <ChapterTab />
        <TagFields layer='plain' />
      </>,
    )
    const type = screen.getByRole('combobox', { name: 'Type' })
    type.focus()
    fireEvent.keyDown(type, { key: 'ArrowDown' })
    expect(useKoharuStore.getState().selectedLayers).toEqual(['flagged'])
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument()
    expect(document.activeElement).not.toBe(type)

    useKoharuStore.setState({ selectedLayers: ['plain'] })
    fireEvent.click(screen.getByRole('combobox', { name: 'Type' }))
    const list = await screen.findByRole('listbox')
    fireEvent.keyDown(list, { key: 'ArrowDown' })
    expect(useKoharuStore.getState().selectedLayers).toEqual(['plain'])
  })

  it('leaves the stepping bar out until it is turned on in Features', () => {
    useChapterView.setState({ filter: 'flagged', flagKind: null, nowhere: null })
    open(<TagFields layer='flagged' />)
    expect(screen.getByRole('combobox', { name: 'Type' })).toBeInTheDocument()
    expect(
      screen.queryByRole('combobox', { name: 'Lines ↑↓ step through' }),
    ).not.toBeInTheDocument()
  })

  it('says when stepping has nowhere to go, and offers every line', () => {
    useChapterView.setState({ filter: 'flagged', flagKind: null, nowhere: null })
    useKoharuStore.setState({ selectedLayers: ['flagged'] })
    open(<TagFields layer='flagged' />)

    act(() => step(1))
    expect(useKoharuStore.getState().selectedLayers).toEqual(['flagged'])
    expect(screen.getByRole('status')).toHaveTextContent('No other flagged lines to step to.')

    fireEvent.click(screen.getByRole('button', { name: 'Show all lines' }))
    expect(useChapterView.getState()).toMatchObject({ filter: 'all', nowhere: null })
    expect(screen.queryByRole('status')).not.toBeInTheDocument()
  })

  it("offers any flag when F finds none of the Flagged filter's kind", () => {
    useChapterView.setState({ filter: 'all', flagKind: 'overflow', nowhere: null })
    useKoharuStore.setState({ selectedLayers: ['plain'] })
    open(<TagFields layer='plain' />)

    act(() => step(1, 'flagged'))
    expect(screen.getByRole('status')).toHaveTextContent(
      'No other lines flagged Overflow to step to.',
    )
    fireEvent.click(screen.getByRole('button', { name: 'Any flag' }))
    expect(useChapterView.getState()).toMatchObject({ flagKind: null, nowhere: null })
  })
})

describe('Marking the whole chapter reviewed', () => {
  const line = (layer: string, reviewed: boolean, flag: 'check' | 'doubt' | null) =>
    ({
      ...block(layer, 'page-1', flag === 'check'),
      tags: { ...block(layer, 'page-1', false).tags, reviewed },
      flags: flag === 'doubt' ? ['no_japanese'] : [],
    }) as unknown as Block

  const withLines = (blocks: Block[]) =>
    ({
      ...chapter,
      pages: [{ page: 'page-1', label: '001.jpg', blocks }],
    }) as unknown as ChapterTags

  it('asks first, saying how many lines it marks and leaves, then marks them in one call', async () => {
    useChapterView.setState({ filter: 'all', flagKind: null, open: 'review' })
    const review = vi.spyOn(commands, 'reviewChapter').mockResolvedValue(null)
    open(
      <ChapterTab />,
      withLines([
        line('done', true, null),
        line('plain', false, null),
        line('other', false, null),
        line('checked', false, 'check'),
        line('doubted', false, 'doubt'),
      ]),
    )
    const ask = () =>
      fireEvent.click(
        screen.getByRole('button', { name: 'Mark the rest of the chapter reviewed…' }),
      )

    ask()
    fireEvent.click(await screen.findByRole('button', { name: 'Cancel' }))
    await vi.waitFor(() => expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument())
    expect(review).not.toHaveBeenCalled()

    ask()
    const dialog = await screen.findByRole('alertdialog')
    expect(dialog).toHaveTextContent('Mark 2 lines reviewed?')
    expect(dialog).toHaveTextContent('but the 2 lines flagged, which stay unreviewed')
    fireEvent.click(screen.getByRole('button', { name: 'Mark 2 lines reviewed' }))
    await vi.waitFor(() => expect(review).toHaveBeenCalledOnce())
  })

  it('offers the flagged lines once only they are left, and nothing once all are reviewed', () => {
    useChapterView.setState({ filter: 'all', flagKind: 'agent', open: 'review' })
    const { unmount } = open(
      <ChapterTab />,
      withLines([line('done', true, null), line('checked', false, 'check')]),
    )

    expect(screen.queryByRole('button', { name: /^Mark the rest/ })).not.toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Show them' }))
    expect(useChapterView.getState()).toMatchObject({ filter: 'flagged', flagKind: null })
    unmount()

    open(<ChapterTab />, withLines([line('done', true, null), line('also', true, null)]))
    expect(
      screen.queryByRole('button', { name: /^Mark the rest|Show them/ }),
    ).not.toBeInTheDocument()
  })
})

describe("Review's list of lines", () => {
  const page = (blocks: Block[]) =>
    ({
      ...chapter,
      pages: [{ page: 'page-1', label: '001.jpg', blocks }, chapter.pages[1]],
    }) as unknown as ChapterTags
  const lines = page([
    { ...block('one', 'page-1', false), translation: 'One' },
    { ...block('two', 'page-1', false), translation: 'Two' },
    { ...block('three', 'page-1', true), translation: 'Three' },
    { ...block('four', 'page-1', false), translation: 'Four' },
  ] as Block[])
  const row = (layer: string) => document.querySelector(`[data-line="${layer}"]`) as HTMLElement

  it("opens the canvas's page by itself, and points at a row's block", () => {
    useChapterView.setState({ filter: 'all', flagKind: null, open: 'review' })
    useKoharuStore.setState({ selectedLayers: [] })
    open(<ChapterTab />, lines)

    expect(within(row('two')).getByText('Two')).toBeInTheDocument()
    // Page 2 isn't on the canvas, so it stays folded.
    expect(row('other')).toBeNull()
    fireEvent.mouseEnter(row('two'))
    expect(useHoveredLine.getState().layer).toBe('two')

    fireEvent.click(screen.getByRole('button', { name: 'Open page 2' }))
    expect(row('other')).not.toBeNull()
  })

  it('selects a row on click, and a run of the rows the filter shows on Shift+click', () => {
    useChapterView.setState({ filter: 'unreviewed', flagKind: null, open: 'review' })
    useKoharuStore.setState({ selectedLayers: [] })
    // Every line left to review but the second, which the filter hides.
    open(
      <ChapterTab />,
      page(
        lines.pages[0]!.blocks.map((entry) => ({
          ...entry,
          tags: { ...entry.tags, reviewed: entry.layer === 'two' },
        })),
      ),
    )
    expect(row('two')).toBeNull()

    fireEvent.click(row('one'))
    expect(useKoharuStore.getState().selectedLayers).toEqual(['one'])
    fireEvent.click(row('three'), { shiftKey: true })
    expect(useKoharuStore.getState().selectedLayers).toEqual(['one', 'three'])
    expect(screen.getByText('2 lines selected')).toBeInTheDocument()

    fireEvent.click(screen.getByRole('button', { name: 'Clear' }))
    expect(useKoharuStore.getState().selectedLayers).toEqual([])
  })

  it('saves both fields on Enter as one edit, and puts them back on Esc', async () => {
    useChapterView.setState({ filter: 'all', flagKind: null, open: 'review' })
    useKoharuStore.setState({ selectedLayers: ['two'] })
    const edit = vi.spyOn(commands, 'applyLineEdits').mockResolvedValue(null)
    open(<ChapterTab />, lines)

    const english = screen.getByRole('textbox', { name: 'English' })
    fireEvent.change(english, { target: { value: 'Two!' } })
    fireEvent.keyDown(english, { key: 'Escape' })
    expect(english).toHaveValue('Two')

    fireEvent.change(screen.getByRole('textbox', { name: 'Japanese' }), {
      target: { value: 'テスト!' },
    })
    fireEvent.change(english, { target: { value: 'Two!' } })
    fireEvent.keyDown(english, { key: 'Enter' })
    await vi.waitFor(() => expect(edit).toHaveBeenCalledOnce())
    expect(edit).toHaveBeenCalledWith(
      [
        { layer: 'two', field: 'japanese', text: 'テスト!' },
        { layer: 'two', field: 'english', text: 'Two!' },
      ],
      'review',
    )
  })

  it('marks the open line reviewed and steps to the next one', async () => {
    useChapterView.setState({ filter: 'all', flagKind: null, open: 'review' })
    useKoharuStore.setState({ selectedLayers: ['two'] })
    const tag = vi.spyOn(commands, 'setBlockTags').mockResolvedValue(null)
    open(
      <ChapterTab />,
      page(
        lines.pages[0]!.blocks.map((entry) => ({
          ...entry,
          tags: { ...entry.tags, reviewed: entry.layer !== 'two' },
        })),
      ),
    )

    fireEvent.click(screen.getByRole('button', { name: 'Reviewed, next' }))
    await vi.waitFor(() => expect(tag).toHaveBeenCalledWith(['two'], [{ reviewed: true }]))
    expect(useKoharuStore.getState().selectedLayers).toEqual(['three'])
  })

  it('says when the filter leaves nothing, and offers every line', () => {
    useChapterView.setState({ filter: 'unreviewed', flagKind: null, open: 'review' })
    useKoharuStore.setState({ selectedLayers: [] })
    open(<ChapterTab />)

    expect(screen.getByText('No line is left to review.')).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Show all 3 lines' }))
    expect(useChapterView.getState().filter).toBe('all')
  })
})
