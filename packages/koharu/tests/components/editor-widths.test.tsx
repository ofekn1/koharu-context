import { act, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

import { resetSizes, saveSizes, setSize, useSizes } from '@/components/controls/sizes'
import { Editor, panelWidths } from '@/components/editor/Editor'

vi.mock('@/components/editor/ActivityCenter', () => ({ ActivityCenter: () => null }))
vi.mock('@/components/editor/CanvasWorkspace', () => ({ CanvasWorkspace: () => null }))
vi.mock('@/components/editor/PageRail', () => ({ PageRail: () => null }))
vi.mock('@/components/editor/Reader', () => ({ Reader: () => null }))
vi.mock('@/components/editor/RightSidebar', () => ({ RightSidebar: () => null }))

const width = (id: string) => parseFloat(document.getElementById(id)!.style.width)

function resize(across: number) {
  act(() => {
    window.innerWidth = across
    window.dispatchEvent(new Event('resize'))
  })
}

/** Drags a panel's edge by `x`, with the panel as wide as its style says. */
function drag(name: string, x: number) {
  const edge = screen.getByRole('separator', { name })
  edge.setPointerCapture = vi.fn()
  fireEvent.pointerDown(edge, { button: 0, clientX: 0, pointerId: 1 })
  fireEvent.pointerMove(edge, { clientX: x, pointerId: 1 })
  fireEvent.lostPointerCapture(edge, { pointerId: 1 })
}

beforeEach(() => {
  resetSizes()
  window.innerWidth = 1920
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(
    function (this: HTMLElement) {
      return { width: parseFloat(this.style.width) } as DOMRect
    },
  )
})

afterEach(() => {
  localStorage.clear()
})

it.each([160, 700, 900, 960, 1280])(
  'gives the panels their widths back after a %ipx window',
  (narrow) => {
    setSize('pages', 420)
    setSize('inspector', 700)
    saveSizes()
    render(<Editor />)
    resize(narrow)
    expect(width('inspector')).toBeLessThan(700)
    resize(1920)
    expect(width('pages')).toBe(420)
    expect(width('inspector')).toBe(700)
  },
)

it('keeps a narrow sidebar whole in half the screen, and after the page rail is dragged there', () => {
  setSize('inspector', 320)
  render(<Editor />)
  resize(960)
  expect(width('inspector')).toBe(320)
  drag('Resize the page rail', 40)
  expect(width('pages')).toBeCloseTo(960 * 0.18 + 40, 0)
  resize(1920)
  expect(width('inspector')).toBe(320)
})

it('follows the window until a panel is dragged', () => {
  render(<Editor />)
  expect(width('pages')).toBeCloseTo(1920 * 0.18)
  expect(width('inspector')).toBeCloseTo(1920 * 0.24)
  resize(1500)
  expect(width('inspector')).toBeCloseTo(1500 * 0.24)
})

it('keeps room for the page from the smallest window up, however wide the panels are', () => {
  for (let across = 900; across <= 2560; across += 20) {
    for (const own of [{}, { pages: 2000, inspector: 2000 }, { pages: 48, inspector: 2000 }]) {
      const { pages, inspector } = panelWidths(across, own)
      expect(across - pages.width - inspector.width).toBeGreaterThanOrEqual(320)
      expect(inspector.width).toBeGreaterThanOrEqual(320)
    }
  }
})

it('has no catch at a default the window has no room for', () => {
  setSize('pages', 300)
  setSize('inspector', 440)
  render(<Editor />)
  resize(920)
  const rail = screen.getByRole('separator', { name: 'Resize the page rail' })
  // Held to its least by the sidebar, just under its default of 165.6.
  expect(width('pages')).toBe(160)
  expect(rail).toHaveAttribute('aria-valuemax', '160')
  expect(rail).toHaveAttribute('aria-valuenow', '160')
  drag('Resize the page rail', 1)
  expect(useSizes.getState().pages).toBe(160)
  drag('Resize the page rail', -100)
  expect(rail).toHaveAttribute('aria-valuenow', '48')
})

it('leaves a panel folded only when the user folds it', () => {
  render(<Editor />)
  drag('Resize the right sidebar', 1920 * 0.24 - 60)
  expect(width('inspector')).toBe(48)
  resize(960)
  resize(1920)
  expect(width('inspector')).toBe(48)
  fireEvent.doubleClick(screen.getByRole('separator', { name: 'Resize the right sidebar' }))
  expect(width('inspector')).toBeCloseTo(1920 * 0.24)
})
