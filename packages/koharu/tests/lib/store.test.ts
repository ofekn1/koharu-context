import { describe, expect, it } from 'vitest'

import { receiveDownload, shortcutKey, useKoharuStore } from '@/lib/store'

describe('editor state', () => {
  it('retains failed downloads until they are dismissed', () => {
    useKoharuStore.setState({ downloads: {} })
    receiveDownload({
      state: 'failed',
      id: 9,
      name: 'weights.bin',
      completed: 0,
      total: 0,
      error: 'network unavailable',
    })
    expect(useKoharuStore.getState().downloads[9]).toMatchObject({
      state: 'failed',
      name: 'weights.bin',
    })

    useKoharuStore.getState().dismissDownload(9)
    expect(useKoharuStore.getState().downloads[9]).toBeUndefined()
  })

  it('defaults paint brush color to pure white (#FFFFFF)', () => {
    expect(useKoharuStore.getState().brush.color).toBe('#FFFFFF')
  })
})

describe('a shortcut key', () => {
  it('is the Latin character a key types, or its US letter where that types none', () => {
    // Hebrew types ז on the US Z key and ה on the US V key.
    expect(shortcutKey({ key: 'ז', code: 'KeyZ' })).toBe('z')
    expect(shortcutKey({ key: 'ה', code: 'KeyV' })).toBe('v')
    // AZERTY types W on the US Z key: the typed letter wins.
    expect(shortcutKey({ key: 'W', code: 'KeyZ' })).toBe('w')
    expect(shortcutKey({ key: '0', code: 'Digit0' })).toBe('0')
    expect(shortcutKey({ key: 'PageDown', code: 'PageDown' })).toBe('pagedown')
  })
})
