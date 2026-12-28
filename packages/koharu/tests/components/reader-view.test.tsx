import { QueryClientProvider } from '@tanstack/react-query'
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { beforeEach, describe, expect, it, vi } from 'vitest'

import { chapterTagsKey } from '@/components/chapter/api'
import { Reader } from '@/components/editor/Reader'
import { pageKey, pagesKey, projectKey, queryClient } from '@/lib/queries'
import { useKoharuStore } from '@/lib/store'
import { commands, type Block, type LineFlag } from '@koharu/bridge/protocol'

const canvas = vi.hoisted(() => ({
  resize: vi.fn(),
  setView: vi.fn(),
  setFacing: vi.fn(() => true),
  clearFacing: vi.fn(),
  beginTransform: vi.fn(),
  beginStroke: vi.fn(),
  dispose: vi.fn(),
}))
const canvasState = vi.hoisted(() => ({
  canvas,
  error: null as Error | null,
  generation: 1 as number | null,
  hasFrame: true,
  retry: vi.fn(),
  status: 'ready' as const,
}))
const prefetchCanvasPages = vi.hoisted(() =>
  vi.fn(async (pages: string[]) =>
    pages.map((page) => ({
      revision: 1,
      page: { id: page, label: page, size: { width: 800, height: 1200 }, layers: [], regions: [] },
    })),
  ),
)
const goToPage = vi.hoisted(() => vi.fn())

vi.mock('@/components/editor/useCanvas', () => ({ useCanvas: () => canvasState }))
vi.mock('@koharu/bridge/canvas', () => ({
  prefetchCanvasPages,
  workspaceColor: () => [245, 245, 245],
}))
vi.mock('@/components/chapter/api', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/components/chapter/api')>()),
  goToPage,
}))

const pageIds = ['p1', 'p2', 'p3', 'p4', 'p5']

function open(active: string, [width, height]: [number, number]) {
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue(
    new DOMRect(0, 0, width, height),
  )
  queryClient.setQueryData(projectKey, {
    name: 'Book',
    revision: 1,
    active_page: active,
    can_undo: false,
    can_redo: false,
  })
  queryClient.setQueryData(
    pagesKey,
    pageIds.map((id) => ({
      id,
      label: id,
      size: { width: 800, height: 1200 },
      source_asset: `${id}-file`,
      layer_count: 0,
    })),
  )
  useKoharuStore.setState({
    canvasPage: active,
    canvasRevision: 1,
    canvasGeneration: 1,
    canvasSize: [800, 1200],
    reading: true,
  })
  render(
    <QueryClientProvider client={queryClient}>
      <Reader />
    </QueryClientProvider>,
  )
}

/** A chapter whose pages 2 and 3 each have one block, with `flags` on page 2's. */
function tag(flags: LineFlag[] = []) {
  const block = (page: string, line_flags: LineFlag[]) =>
    ({ layer: `${page}-line`, page, flags: [], line_flags, area: [100, 100, 300, 300] }) as unknown
  queryClient.setQueryData([...chapterTagsKey, 'Book', 1], {
    pages: [
      { page: 'p2', label: 'p2', blocks: [block('p2', flags) as Block] },
      { page: 'p3', label: 'p3', blocks: [block('p3', []) as Block] },
    ],
  })
}

// Pages of 800 by 1200 in a window of 1600 by 1200 show at their own size: page 3 on the left half
// and page 2 on the right.
const fullSize = [1600, 1200] as [number, number]

const field = () => screen.getByRole('textbox', { name: 'Note on this line' })

async function rightClick(x: number, y: number) {
  await waitFor(() => expect(canvas.setFacing).toHaveBeenCalled())
  fireEvent.contextMenu(screen.getAllByRole('button', { name: 'Next page' })[0], {
    clientX: x,
    clientY: y,
  })
}

function showPage(page: string) {
  queryClient.setQueryData(projectKey, {
    name: 'Book',
    revision: 1,
    active_page: page,
    can_undo: false,
    can_redo: false,
  })
  useKoharuStore.setState({ canvasPage: page })
}

beforeEach(() => {
  window.localStorage.clear()
  canvas.setFacing.mockClear()
  canvas.clearFacing.mockClear()
  prefetchCanvasPages.mockClear()
  goToPage.mockClear()
})

describe('Reader', () => {
  it('shows a wide window two pages at a time, the later on the left', async () => {
    open('p2', [1600, 900])
    await waitFor(() => expect(canvas.setFacing).toHaveBeenCalledWith('p3', 1, 'left'))
    expect(prefetchCanvasPages).toHaveBeenCalledWith(['p3'])
    expect(screen.getByText('2–3 / 5')).toBeInTheDocument()
    expect(canvas.beginTransform).not.toHaveBeenCalled()
    expect(canvas.beginStroke).not.toHaveBeenCalled()
  })

  it('turns a spread forward right to left by ←', () => {
    open('p2', [1600, 900])
    fireEvent.keyDown(window, { key: 'ArrowLeft' })
    expect(goToPage).toHaveBeenLastCalledWith('p4')
  })

  it('turns a spread forward right to left by a click on the left half', () => {
    open('p2', [1600, 900])
    const [leftHalf] = screen.getAllByRole('button', { name: 'Next page' })
    expect(leftHalf).toHaveClass('left-0')
    fireEvent.click(leftHalf)
    expect(goToPage).toHaveBeenLastCalledWith('p4')
  })

  it('turns back from a spread and goes to the last spread with End', () => {
    open('p4', [1600, 900])
    fireEvent.keyDown(window, { key: 'ArrowRight' })
    expect(goToPage).toHaveBeenLastCalledWith('p2')
    // The window answers the turn.
    act(() => showPage('p2'))
    fireEvent.keyDown(window, { key: 'End' })
    expect(goToPage).toHaveBeenLastCalledWith('p4')
  })

  it('shows a narrow window one page at a time, without a facing page', async () => {
    open('p2', [600, 900])
    await waitFor(() => expect(canvas.clearFacing).toHaveBeenCalled())
    expect(canvas.setFacing).not.toHaveBeenCalled()
    expect(screen.getByText('2 / 5')).toBeInTheDocument()
    fireEvent.keyDown(window, { key: ' ' })
    expect(goToPage).toHaveBeenLastCalledWith('p3')
  })

  it('pairs the first two pages once Cover alone is off', () => {
    open('p2', [1600, 900])
    const cover = screen.getByRole('button', { name: 'Cover alone' })
    expect(cover).toHaveAttribute('aria-pressed', 'true')
    fireEvent.click(cover)
    // Page 2 now faces page 1, so the spread starts on page 1.
    expect(goToPage).toHaveBeenLastCalledWith('p1')
  })

  it('gives the keys back to the reader after a click on the indicator', () => {
    open('p2', [1600, 900])
    const direction = screen.getByRole('button', { name: 'Right to left' })
    fireEvent.click(direction, { detail: 1 })
    expect(direction).not.toHaveFocus()
    // Space turns the page, left to right now, rather than pressing the button again.
    fireEvent.keyDown(document.activeElement!, { key: ' ' })
    expect(goToPage).toHaveBeenLastCalledWith('p4')
    expect(screen.getByRole('button', { name: 'Left to right' })).toBeInTheDocument()

    const cover = screen.getByRole('button', { name: 'Cover alone' })
    cover.focus()
    fireEvent.click(screen.getAllByRole('button', { name: 'Previous page' })[0])
    expect(cover).not.toHaveFocus()
    fireEvent.keyDown(document.activeElement!, { key: ' ' })
    expect(cover).toHaveAttribute('aria-pressed', 'true')
  })

  it('keeps a keyboard press on the indicator focused', () => {
    open('p2', [1600, 900])
    const cover = screen.getByRole('button', { name: 'Cover alone' })
    cover.focus()
    fireEvent.click(cover, { detail: 0 })
    expect(cover).toHaveFocus()
  })

  it('turns from the spread shown after End on the last spread and a new pairing', () => {
    open('p4', [1600, 900])
    fireEvent.keyDown(window, { key: 'End' })
    expect(goToPage).not.toHaveBeenCalled()
    fireEvent.click(screen.getByRole('button', { name: 'Cover alone' }), { detail: 1 })
    // Page 4 now faces page 3.
    expect(goToPage).toHaveBeenLastCalledWith('p3')
    fireEvent.keyDown(window, { key: 'ArrowLeft' })
    expect(goToPage).toHaveBeenLastCalledWith('p5')
    fireEvent.keyDown(window, { key: 'ArrowRight' })
    expect(goToPage).toHaveBeenLastCalledWith('p3')
  })

  it('turns left to right once the direction is switched', () => {
    open('p2', [1600, 900])
    fireEvent.click(screen.getByRole('button', { name: 'Right to left' }))
    fireEvent.keyDown(window, { key: 'ArrowRight' })
    expect(goToPage).toHaveBeenLastCalledWith('p4')
    expect(window.localStorage.getItem('koharu.reader.direction')).toBe('ltr')
  })

  it('leaves a note on the line right-clicked, and Enter saves it', async () => {
    tag()
    const leave = vi.spyOn(commands, 'leaveBlockNote').mockResolvedValue(null)
    open('p2', fullSize)
    // Between the lines there's nothing to note.
    await rightClick(600, 900)
    expect(screen.queryByRole('textbox')).not.toBeInTheDocument()

    await rightClick(1000, 200)
    fireEvent.change(field(), { target: { value: 'too formal' } })
    // A key typed in the note is the note's: no turn, no original page.
    fireEvent.keyDown(field(), { key: 'o', code: 'KeyO' })
    fireEvent.keyDown(field(), { key: 'ArrowLeft' })
    fireEvent.keyDown(field(), { key: 'Enter', shiftKey: true })
    expect(leave).not.toHaveBeenCalled()
    fireEvent.keyDown(field(), { key: 'Enter' })
    expect(leave.mock.calls).toEqual([['p2-line', 'too formal']])
    await waitFor(() => expect(screen.queryByRole('textbox')).not.toBeInTheDocument())
    expect(goToPage).not.toHaveBeenCalled()

    // The facing page's line, with nothing typed.
    await rightClick(200, 200)
    fireEvent.keyDown(field(), { key: 'Enter' })
    expect(leave).toHaveBeenLastCalledWith('p3-line', '')
  })

  it('saves typed words when the note closes any way but Escape', async () => {
    tag()
    const leave = vi.spyOn(commands, 'leaveBlockNote').mockResolvedValue(null)
    open('p2', fullSize)
    await rightClick(1000, 200)
    fireEvent.change(field(), { target: { value: 'dropped' } })
    fireEvent.keyDown(field(), { key: 'Escape' })
    await waitFor(() => expect(screen.queryByRole('textbox')).not.toBeInTheDocument())
    expect(leave).not.toHaveBeenCalled()

    await rightClick(1000, 200)
    fireEvent.change(field(), { target: { value: 'kept' } })
    act(() => showPage('p4'))
    await waitFor(() => expect(leave.mock.calls).toEqual([['p2-line', 'kept']]))
  })

  it('keeps the box and its words when the note fails to save', async () => {
    tag()
    const leave = vi.spyOn(commands, 'leaveBlockNote').mockRejectedValueOnce('disk full')
    open('p2', fullSize)
    await rightClick(1000, 200)
    fireEvent.change(field(), { target: { value: 'too formal' } })
    fireEvent.keyDown(field(), { key: 'Enter' })
    await waitFor(() => expect(field()).not.toHaveAttribute('readonly'))
    expect(field()).toHaveValue('too formal')
    leave.mockResolvedValue(null)
    fireEvent.keyDown(field(), { key: 'Enter' })
    await waitFor(() => expect(screen.queryByRole('textbox')).not.toBeInTheDocument())
    expect(leave).toHaveBeenCalledTimes(2)
  })

  /** Presses beside the box, over the page. */
  const pressBeside = () => {
    const beside = screen.getByTestId('reader-note-backdrop')
    fireEvent.pointerDown(beside, { pointerType: 'mouse' })
    fireEvent.mouseDown(beside)
    fireEvent.pointerUp(beside, { pointerType: 'mouse' })
    fireEvent.mouseUp(beside)
    fireEvent.click(beside)
  }

  it('keeps the box and its words when a click beside it fails to save them', async () => {
    tag()
    const leave = vi.spyOn(commands, 'leaveBlockNote').mockRejectedValueOnce('disk full')
    open('p2', fullSize)
    await rightClick(1000, 200)
    fireEvent.change(field(), { target: { value: 'too formal' } })
    pressBeside()
    await waitFor(() => expect(leave).toHaveBeenCalledTimes(1))
    await waitFor(() => expect(field()).not.toHaveAttribute('readonly'))
    expect(field()).toHaveValue('too formal')
    leave.mockResolvedValue(null)
    pressBeside()
    await waitFor(() => expect(screen.queryByRole('textbox')).not.toBeInTheDocument())
    expect(leave.mock.calls).toEqual([
      ['p2-line', 'too formal'],
      ['p2-line', 'too formal'],
    ])
    expect(goToPage).not.toHaveBeenCalled()
  })

  it('saves once when the page turns while a note is being saved', async () => {
    tag()
    let saved = () => {}
    const leave = vi
      .spyOn(commands, 'leaveBlockNote')
      .mockReturnValue(new Promise((resolve) => (saved = () => resolve(null))))
    open('p2', fullSize)
    await rightClick(1000, 200)
    fireEvent.change(field(), { target: { value: 'too formal' } })
    fireEvent.keyDown(field(), { key: 'Enter' })
    act(() => showPage('p4'))
    await waitFor(() => expect(screen.queryByRole('textbox')).not.toBeInTheDocument())
    await act(async () => saved())
    expect(leave).toHaveBeenCalledTimes(1)
  })

  it('leaves the keys to an open note, wherever the focus is', async () => {
    tag()
    open('p2', fullSize)
    await rightClick(1000, 200)
    const save = screen.getByRole('button', { name: 'Save' })
    save.focus()
    for (const target of [save, window]) {
      fireEvent.keyDown(target, { key: 'o', code: 'KeyO' })
      fireEvent.keyDown(target, { key: 'ArrowLeft' })
      fireEvent.keyDown(target, { key: 'End' })
    }
    expect(screen.queryByText('Original page')).not.toBeInTheDocument()
    expect(goToPage).not.toHaveBeenCalled()
    expect(field()).toBeInTheDocument()
  })

  it('opens no note while the original page shows', async () => {
    tag()
    vi.spyOn(commands, 'getOriginalPage').mockReturnValue(new Promise(() => undefined))
    open('p2', fullSize)
    fireEvent.keyDown(window, { key: 'o', code: 'KeyO' })
    await rightClick(1000, 200)
    fireEvent.keyUp(window, { key: 'o', code: 'KeyO' })
    expect(screen.getAllByRole('button', { name: 'Next page' })).not.toHaveLength(0)
    expect(screen.queryByRole('textbox')).not.toBeInTheDocument()
  })

  it('finds a moved line where its lettering is, on either page', async () => {
    tag()
    const box = [
      { x: 500, y: 800 },
      { x: 700, y: 800 },
      { x: 700, y: 900 },
      { x: 500, y: 900 },
    ]
    const page = (id: string) => ({
      id,
      label: id,
      size: { width: 800, height: 1200 },
      layers: [{ type: 'text', id: `${id}-line`, geometry: { points: box } }],
      regions: [],
    })
    prefetchCanvasPages.mockImplementation(
      async (pages) => pages.map((id) => ({ revision: 1, page: page(id) })) as never,
    )
    queryClient.setQueryData(pageKey, page('p2'))
    const leave = vi.spyOn(commands, 'leaveBlockNote').mockResolvedValue(null)
    open('p2', fullSize)
    // Where the Japanese was, there's nothing now.
    await rightClick(1000, 200)
    expect(screen.queryByRole('textbox')).not.toBeInTheDocument()
    for (const [x, line] of [
      [1400, 'p2-line'],
      [600, 'p3-line'],
    ] as const) {
      await rightClick(x, 850)
      fireEvent.keyDown(field(), { key: 'Enter' })
      await waitFor(() => expect(leave).toHaveBeenLastCalledWith(line, ''))
      await waitFor(() => expect(screen.queryByRole('textbox')).not.toBeInTheDocument())
    }
  })

  it('flags a noted line, whose flag opens the note again', async () => {
    tag([
      { check: 'agent', note: "an agent's" },
      { check: 'reader', note: 'too formal' },
    ])
    open('p2', fullSize)
    await waitFor(() => expect(canvas.setFacing).toHaveBeenCalled())
    const flags = screen.getAllByRole('button', { name: /^Note: / })
    expect(flags.map((flag) => flag.getAttribute('aria-label'))).toEqual(['Note: too formal'])
    fireEvent.click(flags[0])
    expect(field()).toHaveValue('too formal')
    // The flag and its card give way to the box.
    expect(screen.queryByRole('button', { name: /^Note: / })).not.toBeInTheDocument()
  })

  it('shows both pages as imported while the key is held', async () => {
    tag([{ check: 'reader', note: 'too formal' }])
    URL.createObjectURL = vi.fn(() => 'blob:page')
    URL.revokeObjectURL = vi.fn()
    const read = vi.spyOn(commands, 'getOriginalPage').mockResolvedValue([1, 2, 3])
    open('p2', fullSize)
    await waitFor(() => expect(canvas.setFacing).toHaveBeenCalled())
    expect(read).not.toHaveBeenCalled()
    const shown = () =>
      [...document.querySelectorAll<HTMLElement>('[data-original]')].map((page) => [
        page.dataset.original,
        page.style.left,
        page.style.width,
      ])

    fireEvent.keyDown(window, { key: 'o', code: 'KeyO' })
    expect(screen.getByText('Original page')).toBeInTheDocument()
    await waitFor(() =>
      expect(shown()).toEqual([
        ['p2', '800px', '800px'],
        ['p3', '0px', '800px'],
      ]),
    )
    expect(screen.queryByRole('button', { name: /^Note: / })).not.toBeInTheDocument()
    fireEvent.keyUp(window, { key: 'O', code: 'KeyO' })
    expect(shown()).toEqual([])
    expect(screen.getByRole('button', { name: /^Note: / })).toBeInTheDocument()

    // Another window taking the keyboard lets go too: the key's release never arrives.
    fireEvent.keyDown(window, { key: 'o', code: 'KeyO' })
    fireEvent.blur(window)
    expect(screen.queryByText('Original page')).not.toBeInTheDocument()
  })
})
