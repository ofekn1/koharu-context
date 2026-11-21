import { describe, expect, it, vi } from 'vitest'

import {
  activateCanvas,
  // Fork: the shared device's test below.
  createCanvas,
  prefetchCanvasPages,
  previewCanvasOpacity,
  showCanvasPage,
  type Canvas,
} from '@koharu/bridge/canvas'

const commands = vi.hoisted(() => ({
  prepareCanvasPage: vi.fn(),
  getCanvasPageManifest: vi.fn(),
  getCanvasPageResource: vi.fn(),
}))

// Fork: for the shared device's test. As wasm-bindgen's handles do, `free` throws while an async call still borrows the value.
const wasm = vi.hoisted(() => {
  let borrowed = 0
  let release = () => {}
  const handle = {
    setDeviceLostCallback: vi.fn(),
    dispose: vi.fn(),
    free: vi.fn(() => {
      if (borrowed > 0)
        throw new Error('attempted to take ownership of Rust value while it was borrowed')
    }),
    installResource: vi.fn(() => {
      borrowed++
      return new Promise<void>((resolve) => {
        release = () => {
          borrowed--
          resolve()
        }
      })
    }),
  }
  return { handle, release: () => release() }
})

vi.mock('@koharu/bridge/protocol', () => ({ commands }))
// Fork: the WASM handle above, for the shared device's test.
vi.mock('../mocks/koharu_canvas', () => ({
  default: async () => undefined,
  createCanvas: async () => wasm.handle,
}))

describe('canvas runtime', () => {
  it('routes inspector previews only to the active canvas', () => {
    const previewOpacity = vi.fn()
    const canvas = { previewOpacity } as unknown as Canvas
    const deactivate = activateCanvas(canvas)

    previewCanvasOpacity('layer', 0.5)
    deactivate()
    previewCanvasOpacity('layer', null)

    expect(previewOpacity).toHaveBeenCalledOnce()
    expect(previewOpacity).toHaveBeenCalledWith('layer', 0.5)
  })

  it('shows a cached page immediately on the active canvas', () => {
    const activatePage = vi.fn(() => true)
    const canvas = { activatePage } as unknown as Canvas
    const deactivate = activateCanvas(canvas)

    expect(showCanvasPage('page', 4)).toBe(true)
    deactivate()

    expect(activatePage).toHaveBeenCalledWith('page', 4)
  })

  it('prepares and installs adjacent page resources before caching the frame', async () => {
    const order: string[] = []
    const prepared = {
      revision: 4,
      page: { id: 'page' },
    }
    commands.prepareCanvasPage.mockResolvedValue(prepared)
    commands.getCanvasPageManifest.mockResolvedValue(new ArrayBuffer(1))
    commands.getCanvasPageResource.mockResolvedValue(new ArrayBuffer(1))
    const canvas = {
      stageManifest: vi.fn(() => ({ token: 7, missing: ['resource'] })),
      installResource: vi.fn(async () => void order.push('resource')),
      cacheFrame: vi.fn(() => {
        order.push('frame')
        return true
      }),
    } as unknown as Canvas
    const deactivate = activateCanvas(canvas)

    const result = await prefetchCanvasPages(['page'])
    deactivate()

    expect(commands.prepareCanvasPage).toHaveBeenCalledWith('page')
    expect(commands.getCanvasPageManifest).toHaveBeenCalledWith('page', 4)
    expect(commands.getCanvasPageResource).toHaveBeenCalledWith('page', 4, 'resource')
    expect(canvas.cacheFrame).toHaveBeenCalledWith(7, 'page')
    expect(order).toEqual(['resource', 'frame'])
    expect(result).toEqual([prepared])
  })

  it('does not expose page data when the frame was rejected by the cache', async () => {
    commands.prepareCanvasPage.mockResolvedValue({ revision: 4, page: { id: 'page' } })
    commands.getCanvasPageManifest.mockResolvedValue(new ArrayBuffer(1))
    const canvas = {
      stageManifest: vi.fn(() => ({ token: 7, missing: [] })),
      cacheFrame: vi.fn(() => false),
    } as unknown as Canvas
    const deactivate = activateCanvas(canvas)

    const result = await prefetchCanvasPages(['page'])
    deactivate()

    expect(result).toEqual([])
  })

  // Fork: with the shared device, a canvas closed during its first page loads is freed once its calls settle.
  it('frees a canvas disposed during a resource install once the install settles', async () => {
    const canvas = await createCanvas(document.createElement('canvas'), () => undefined)
    const install = canvas.installResource('resource', new Uint8Array(1))

    expect(() => canvas.dispose()).not.toThrow()
    expect(wasm.handle.dispose).toHaveBeenCalledOnce()
    expect(wasm.handle.free).not.toHaveBeenCalled()

    wasm.release()
    await install

    expect(wasm.handle.free).toHaveBeenCalledOnce()
    await expect(canvas.installResource('resource', new Uint8Array(1))).rejects.toThrow('disposed')
  })
})
