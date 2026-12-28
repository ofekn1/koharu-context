import { describe, expect, it } from 'vitest'

import {
  blockAt,
  facingSide,
  halfTurns,
  keyTurn,
  singles,
  spreadLabel,
  spreadPlaces,
  spreadSize,
  spreads,
  turned,
  type PlacedBlock,
} from '@/components/editor/spreads'

describe('reader spreads', () => {
  it('stands the cover alone, then pairs the pages two at a time', () => {
    expect(spreads(6, true)).toEqual([[0], [1, 2], [3, 4], [5]])
    expect(spreads(5, true)).toEqual([[0], [1, 2], [3, 4]])
  })

  it('shifts the pairing by one page without Cover alone', () => {
    expect(spreads(6, false)).toEqual([
      [0, 1],
      [2, 3],
      [4, 5],
    ])
    expect(spreads(5, false)).toEqual([[0, 1], [2, 3], [4]])
  })

  it('pairs nothing in an empty chapter, and one page alone either way', () => {
    expect(spreads(0, true)).toEqual([])
    expect(spreads(0, false)).toEqual([])
    expect(spreads(1, true)).toEqual([[0]])
    expect(spreads(1, false)).toEqual([[0]])
  })

  it('shows one page at a time in a narrow window', () => {
    expect(singles(3)).toEqual([[0], [1], [2]])
  })

  it('labels a spread by its pages and the chapter by its count', () => {
    expect(spreadLabel([3, 4], 21)).toBe('4–5 / 21')
    expect(spreadLabel([0], 21)).toBe('1 / 21')
    expect(spreadLabel(undefined, 21)).toBe('– / 21')
  })

  it('sizes a spread as koharu-canvas lays it out', () => {
    expect(spreadSize({ width: 800, height: 1000 }, { width: 780, height: 1200 })).toEqual([
      1580, 1200,
    ])
    expect(spreadSize({ width: 800, height: 1000 }, null)).toEqual([800, 1000])
  })
})

describe('reader turning', () => {
  it('maps the arrows across by direction and the rest always the same way', () => {
    expect(keyTurn('ArrowLeft', 'rtl')).toBe(1)
    expect(keyTurn('ArrowRight', 'rtl')).toBe(-1)
    expect(keyTurn('ArrowLeft', 'ltr')).toBe(-1)
    expect(keyTurn('ArrowRight', 'ltr')).toBe(1)
    for (const direction of ['rtl', 'ltr'] as const) {
      expect(keyTurn('ArrowDown', direction)).toBe(1)
      expect(keyTurn('PageDown', direction)).toBe(1)
      expect(keyTurn(' ', direction)).toBe(1)
      expect(keyTurn('ArrowUp', direction)).toBe(-1)
      expect(keyTurn('PageUp', direction)).toBe(-1)
      expect(keyTurn('Home', direction)).toBe('first')
      expect(keyTurn('End', direction)).toBe('last')
      expect(keyTurn('a', direction)).toBeNull()
    }
  })

  it('turns forward with the left half and puts the later page on the left, right to left', () => {
    expect(halfTurns('rtl')).toEqual([1, -1])
    expect(halfTurns('ltr')).toEqual([-1, 1])
    expect(facingSide('rtl')).toBe('left')
    expect(facingSide('ltr')).toBe('right')
  })

  it('keeps a turn within the chapter', () => {
    expect(turned(4, 1, 1)).toBe(2)
    expect(turned(4, 1, -1)).toBe(0)
    expect(turned(4, 3, 1)).toBeNull()
    expect(turned(4, 0, -1)).toBeNull()
    expect(turned(4, 2, 5)).toBe(3)
    expect(turned(0, 0, 1)).toBeNull()
  })

  it('places the pages as the canvas does, each centred on the taller one', () => {
    const page = { width: 800, height: 1000 }
    const facing = { width: 780, height: 1200 }
    expect(spreadPlaces(page, facing, 'left')).toEqual([
      [780, 100],
      [0, 0],
    ])
    expect(spreadPlaces(page, facing, 'right')).toEqual([
      [0, 100],
      [800, 0],
    ])
    expect(spreadPlaces(page, null, 'left')[0]).toEqual([0, 0])
  })

  it('takes a right-click for the smallest box it is in, or the nearest within reach', () => {
    const placed = (layer: string, left: number, top: number, width: number, height: number) =>
      ({ block: { layer }, frame: { left, top, width, height, angle: 0 } }) as PlacedBlock
    const blocks = [
      placed('whole', 0, 0, 200, 200),
      placed('piece', 50, 50, 40, 40),
      placed('beside', 220, 0, 100, 100),
    ]
    const at = (x: number, y: number) => blockAt(blocks, x, y)?.block.layer ?? null
    expect(at(60, 60)).toBe('piece')
    expect(at(150, 150)).toBe('whole')
    expect(at(212, 50)).toBe('beside')
    expect(at(330, 50)).toBe('beside')
    expect(at(400, 300)).toBeNull()
  })

  it('starts from the first or the last spread when no spread shows', () => {
    expect(turned(4, -1, 1)).toBe(0)
    expect(turned(4, -1, -1)).toBe(3)
  })
})
