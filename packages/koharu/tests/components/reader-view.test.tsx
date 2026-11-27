import { QueryClientProvider } from '@tanstack/react-query'
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { beforeEach, describe, expect, it, vi } from 'vitest'

import { Reader } from '@/components/editor/Reader'
import { pagesKey, projectKey, queryClient } from '@/lib/queries'
import { useKoharuStore } from '@/lib/store'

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
      source_asset: null,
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
})
