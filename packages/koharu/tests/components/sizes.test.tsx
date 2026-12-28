import { fireEvent, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import type { ReactNode } from 'react'
import { beforeEach, describe, expect, it, vi } from 'vitest'

import { ResizeEdge } from '@/components/controls/ResizeEdge'
import { anySize, resetSizes, saveSizes, setSize, useSizes } from '@/components/controls/sizes'
import { SizedTable, type Column } from '@/components/series/SizedTable'

const SAVED = 'koharu-fork.sizes'
const kept = () => JSON.parse(localStorage.getItem(SAVED) ?? '{}')

/** An element at its part's size, held to `cap` as a small window's CSS does. */
function Sized({ part, cap, children }: { part: string; cap?: number; children: ReactNode }) {
  const size = useSizes((sizes) => sizes[part]) ?? 150
  return <div data-size={Math.min(size, cap ?? size)}>{children}</div>
}

/** Drags an edge by `x` and `y`. */
function drag(edge: HTMLElement, x: number, y = 0, altKey = false) {
  edge.setPointerCapture = vi.fn()
  fireEvent.pointerDown(edge, { button: 0, clientX: 100, clientY: 100, pointerId: 1 })
  fireEvent.pointerMove(edge, { clientX: 100 + x, clientY: 100 + y, pointerId: 1, altKey })
  fireEvent.lostPointerCapture(edge, { pointerId: 1 })
  // Moves after the drag are the pointer passing by.
  fireEvent.pointerMove(edge, { clientX: 900, clientY: 900, pointerId: 1 })
}

const columnWidth = (cell: HTMLTableCellElement) =>
  parseInt(document.querySelectorAll('col')[cell.cellIndex]!.style.width)

beforeEach(() => {
  localStorage.clear()
  resetSizes()
  // jsdom lays nothing out: a part is as large as it's told, and a heading as its column.
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(
    function (this: HTMLElement) {
      const size = this instanceof HTMLTableCellElement ? columnWidth(this) : this.dataset.size
      return { width: Number(size), height: Number(size) } as DOMRect
    },
  )
})

const list = (cap?: number) => (
  <Sized part='list' cap={cap}>
    <ResizeEdge part='list' label='List' initial={150} min={100} max={300} />
  </Sized>
)

describe('an edge that resizes', () => {
  it('follows the pointer from the size on screen, within its limits, and is kept', () => {
    render(list())
    const edge = screen.getByRole('separator', { name: 'List' })
    drag(edge, 40)
    expect(useSizes.getState().list).toBe(190)
    expect(kept()).toEqual({ list: 190 })
    drag(edge, 900)
    expect(kept()).toEqual({ list: 300 })
    drag(edge, -900)
    expect(kept()).toEqual({ list: 100 })
    expect(edge).toHaveAttribute('aria-valuenow', '100')
  })

  it('keeps the size it stopped at in a window too small for its widest', () => {
    render(list(240))
    const edge = screen.getByRole('separator', { name: 'List' })
    drag(edge, 900)
    expect(kept()).toEqual({ list: 240 })
    for (let press = 0; press < 3; press++) fireEvent.keyDown(edge, { key: 'ArrowRight' })
    expect(kept()).toEqual({ list: 240 })
  })

  it('keeps a wider window’s size when only pressed in a smaller one', () => {
    setSize('list', 300)
    saveSizes()
    render(list(240))
    drag(screen.getByRole('separator', { name: 'List' }), 0)
    expect(kept()).toEqual({ list: 300 })
  })

  it('saves nothing when nothing was resized', () => {
    render(list())
    const edge = screen.getByRole('separator', { name: 'List' })
    drag(edge, 0)
    fireEvent.doubleClick(edge)
    fireEvent.keyDown(edge, { key: 'ArrowRight', ctrlKey: true })
    expect(localStorage).toHaveLength(0)
    saveSizes()
    expect(localStorage).toHaveLength(0)
  })

  it('catches at the default size, which is no size of its own, unless Alt is held', () => {
    setSize('list', 200)
    saveSizes()
    render(list())
    const edge = screen.getByRole('separator', { name: 'List' })
    drag(edge, -43)
    expect(useSizes.getState()).toEqual({})
    expect(localStorage).toHaveLength(0)
    drag(edge, 9)
    expect(kept()).toEqual({ list: 159 })
    drag(edge, -5, 0, true)
    expect(kept()).toEqual({ list: 154 })
    fireEvent.keyDown(edge, { key: 'ArrowLeft' })
    fireEvent.keyDown(edge, { key: 'ArrowRight' })
    fireEvent.keyDown(edge, { key: 'ArrowRight' })
    expect(kept()).toEqual({ list: 164 })
  })

  it.each(['a double-click', 'Enter'])('goes back to its default alone on %s', (way) => {
    setSize('list', 200)
    setSize('other', 300)
    saveSizes()
    render(list())
    const edge = screen.getByRole('separator', { name: 'List' })
    if (way === 'Enter') fireEvent.keyDown(edge, { key: 'Enter' })
    else fireEvent.doubleClick(edge)
    expect(kept()).toEqual({ other: 300 })
  })

  it('folds past its least, by a drag or a key, and opens again', () => {
    render(
      <Sized part='list'>
        <ResizeEdge part='list' label='List' initial={150} min={100} max={300} fold={40} />
      </Sized>,
    )
    const edge = screen.getByRole('separator', { name: 'List' })
    drag(edge, -75)
    expect(kept()).toEqual({ list: 100 })
    drag(edge, -40)
    expect(kept()).toEqual({ list: 40 })
    fireEvent.keyDown(edge, { key: 'ArrowRight' })
    expect(kept()).toEqual({ list: 100 })
    fireEvent.keyDown(edge, { key: 'ArrowLeft' })
    expect(kept()).toEqual({ list: 40 })
  })

  it('takes a size a fraction off on screen as the whole one it is', () => {
    let off = 0.25
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(
      function (this: HTMLElement) {
        return { width: Number(this.dataset.size) + off } as DOMRect
      },
    )
    setSize('list', 100)
    render(
      <Sized part='list'>
        <ResizeEdge part='list' label='List' initial={150} min={100} max={300} fold={40} />
      </Sized>,
    )
    const edge = screen.getByRole('separator', { name: 'List' })
    fireEvent.keyDown(edge, { key: 'ArrowLeft' })
    expect(kept()).toEqual({ list: 40 })
    fireEvent.keyDown(edge, { key: 'ArrowRight' })
    expect(kept()).toEqual({ list: 100 })
    off = -0.33
    const changed = vi.fn()
    const stop = useSizes.subscribe(changed)
    drag(edge, 80)
    stop()
    expect(kept()).toEqual({ list: 180 })
    expect(changed).toHaveBeenCalledTimes(1)
  })

  it('grows away from its own side', () => {
    render(
      <>
        <Sized part='left'>
          <ResizeEdge part='left' label='Left' edge='left' initial={150} min={100} max={300} />
        </Sized>
        <Sized part='low'>
          <ResizeEdge part='low' label='Low' edge='bottom' initial={150} min={100} max={300} />
        </Sized>
      </>,
    )
    drag(screen.getByRole('separator', { name: 'Left' }), -20)
    drag(screen.getByRole('separator', { name: 'Low' }), 0, 30)
    expect(kept()).toEqual({ left: 170, low: 180 })
  })

  it('takes the arrow keys, which go no further', () => {
    const pressed = vi.fn()
    window.addEventListener('keydown', pressed)
    render(list())
    const edge = screen.getByRole('separator', { name: 'List' })
    fireEvent.keyDown(edge, { key: 'ArrowRight' })
    expect(kept()).toEqual({ list: 160 })
    expect(pressed).not.toHaveBeenCalled()
    fireEvent.keyDown(edge, { key: 'ArrowUp' })
    expect(pressed).toHaveBeenCalledTimes(1)
    window.removeEventListener('keydown', pressed)
  })
})

describe("a table's columns", () => {
  const columns: Column[] = [
    { label: 'ID', width: 110 },
    { label: 'Note' },
    { label: 'Send', width: 52, fixed: true },
    { label: 'Lines', width: 110 },
  ]
  const show = () =>
    render(
      <SizedTable name='terms' columns={columns}>
        <tbody>
          <tr>
            <td>
              <input defaultValue='twelve chars' aria-label='ID' />
            </td>
          </tr>
        </tbody>
      </SizedTable>,
    )
  const widths = () => [...document.querySelectorAll('col')].map((col) => col.style.width)

  it('drag by their edges, and the note takes what they leave', () => {
    show()
    expect(widths()).toEqual(['110px', '', '52px', '110px'])
    expect(screen.getAllByRole('separator')).toHaveLength(2)
    drag(screen.getByRole('separator', { name: 'Resize ID' }), 50)
    drag(screen.getByRole('separator', { name: 'Resize Lines' }), -30)
    expect(widths()).toEqual(['160px', '', '52px', '140px'])
    expect(screen.getByRole('table')).toHaveStyle({ minWidth: '512px' })
  })

  it('fit their widest entry on a double-click', () => {
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(
      function (this: HTMLElement) {
        return { width: this.textContent.length * 10 } as DOMRect
      },
    )
    show()
    fireEvent.doubleClick(screen.getByRole('separator', { name: 'Resize ID' }))
    expect(kept()).toEqual({ 'terms.ID': 136 })
  })

  it('are at their default when the fit is just as wide', () => {
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(
      () => ({ width: 94 }) as DOMRect,
    )
    setSize('terms.ID', 200)
    show()
    fireEvent.doubleClick(screen.getByRole('separator', { name: 'Resize ID' }))
    expect(useSizes.getState()).toEqual({})
  })

  it('go back alone or together from a right-click', async () => {
    setSize('terms.ID', 200)
    setSize('terms.Lines', 200)
    setSize('list', 200)
    show()
    const pick = async (item: string) => {
      fireEvent.contextMenu(screen.getByRole('separator', { name: 'Resize ID' }))
      await userEvent.click(await screen.findByRole('menuitem', { name: item }))
    }
    await pick('Default width')
    expect(kept()).toEqual({ 'terms.Lines': 200, list: 200 })
    await pick("Reset this table's columns")
    expect(kept()).toEqual({ list: 200 })
  })
})

it('puts every size back', async () => {
  expect(anySize()).toBe(false)
  setSize('list', 300)
  render(<button onClick={resetSizes}>Reset</button>)
  await userEvent.click(screen.getByRole('button'))
  expect(anySize()).toBe(false)
  expect(useSizes.getState()).toEqual({})
  expect(localStorage).toHaveLength(0)
})
