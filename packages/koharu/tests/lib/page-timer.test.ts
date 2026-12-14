import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { pageTimer } from '@/components/gallery/sites'

describe("a site chapter's time left", () => {
  beforeEach(() => {
    vi.useFakeTimers()
  })
  afterEach(() => {
    vi.useRealTimers()
  })

  it('comes from the time its pages have taken, once two are in', () => {
    const timer = pageTimer()
    expect(timer({ done: 0, total: 40 })).toBeNull()
    vi.advanceTimersByTime(5000)
    expect(timer({ done: 1, total: 40 })).toBeNull()
    vi.advanceTimersByTime(5000)
    // 10 s for 2 pages, so 38 more take about 3 min.
    expect(timer({ done: 2, total: 40 })).toBe('about 3 min left')
    vi.advanceTimersByTime(180_000)
    expect(timer({ done: 38, total: 40 })).toBe('under a minute left')
    vi.advanceTimersByTime(10_000)
    expect(timer({ done: 40, total: 40 })).toBeNull()
  })
})
