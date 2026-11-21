import { describe, expect, it } from 'vitest'

import { dropPlace } from '@/components/chapter/PageDrag'

// Four pages, 72 px high with a 2 px gap, as the page list lays them out.
const rows = [0, 1, 2, 3].map((index) => ({
  start: index * 74,
  size: 72,
  end: index * 74 + 72,
}))

describe("a page drag's drop place", () => {
  it('puts the last page between the first two', () => {
    // Over the second page's top half: the slot before it.
    expect(dropPlace(rows, 80, 3)).toEqual({ target: 1, line: 73 })
  })

  it('puts a page at the very top and the very end', () => {
    expect(dropPlace(rows, 5, 2)).toEqual({ target: 0, line: 0 })
    expect(dropPlace(rows, 290, 0)).toEqual({ target: 3, line: 294 })
  })

  it('shows no line where the page would stay', () => {
    // Its own top half and the next page's top half both leave it in place.
    expect(dropPlace(rows, 80, 1)).toEqual({ target: 1, line: null })
    expect(dropPlace(rows, 160, 1)).toEqual({ target: 1, line: null })
  })

  it('counts the target among the other pages, as move_page does', () => {
    // Dropped after the third page, the first page is third of the others.
    expect(dropPlace(rows, 230, 0)).toEqual({ target: 2, line: 221 })
  })
})
