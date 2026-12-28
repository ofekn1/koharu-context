import { describe, expect, it } from 'vitest'

import { CHECK_NAME, COMPUTED, flagged, flagKinds, matches } from '@/components/chapter/tags'
import type { Block, Check } from '@koharu/bridge/protocol'

function block(reviewed: boolean, doubts: Block['flags'], checks: Block['line_flags']): Block {
  return { tags: { reviewed }, flags: doubts, line_flags: checks } as unknown as Block
}

describe("the one list of problems' filter", () => {
  const stale = block(true, [], [{ check: 'stale', note: 'was はい' }])
  const doubt = block(false, ['low_score'], [])
  const reviewedDoubt = block(true, ['low_score'], [])
  const both = block(false, ['no_japanese'], [{ check: 'agent', note: 'look' }])

  it('names what flags each line', () => {
    expect(flagKinds(stale)).toEqual(['stale'])
    expect(flagKinds(doubt)).toEqual(['doubt'])
    expect(flagKinds(reviewedDoubt)).toEqual([])
    expect(flagKinds(both).sort()).toEqual(['agent', 'doubt'])
  })

  it('filters by kind, or by anything', () => {
    const blocks = [stale, doubt, reviewedDoubt, both]
    expect(blocks.filter((b) => flagged(b))).toEqual([stale, doubt, both])
    expect(blocks.filter((b) => matches(b, 'flagged', 'stale'))).toEqual([stale])
    expect(blocks.filter((b) => matches(b, 'flagged', 'doubt'))).toEqual([doubt, both])
    // The kind only narrows the Flagged filter.
    expect(blocks.filter((b) => matches(b, 'all', 'stale'))).toEqual(blocks)
  })

  it('offers no clear button on a computed check, as `Check::computed` refuses one', () => {
    const notes = (Object.keys(CHECK_NAME) as Check[]).filter((check) => !COMPUTED[check])
    expect(notes).toEqual(['agent', 'reader'])
  })
})
