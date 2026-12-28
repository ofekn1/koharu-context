import { create } from 'zustand'

import { remember, remembered } from '../series/api'

const SAVED = 'koharu-fork.sizes'

/** Sizes in pixels the user dragged parts of the window to, by part. A part not here has its own
 * default. They're the window's own choice, so they're never in a series' files. */
type Sizes = Record<string, number>

function saved(): Sizes {
  try {
    const sizes: unknown = JSON.parse(remembered(SAVED) ?? '{}')
    if (typeof sizes !== 'object' || sizes === null || Array.isArray(sizes)) return {}
    return Object.fromEntries(
      Object.entries(sizes).filter(([, size]) => Number.isFinite(size) && size > 0),
    )
  } catch {
    return {}
  }
}

export const useSizes = create<Sizes>(saved)

/** Sizes a part in the window, or with null puts it back to its default; `saveSizes` keeps it, once
 * a drag ends. */
export function setSize(part: string, size: number | null): void {
  const { [part]: _, ...sizes } = useSizes.getState()
  useSizes.setState(size === null ? sizes : { ...sizes, [part]: Math.round(size) }, true)
}

export function saveSizes(): void {
  const sizes = useSizes.getState()
  remember(SAVED, Object.keys(sizes).length ? JSON.stringify(sizes) : null)
}

/** Whether any part has a size of the user's own. */
export function anySize(): boolean {
  return Object.keys(useSizes.getState()).length > 0
}

/** Puts every part back to its default. */
export function resetSizes(): void {
  useSizes.setState({}, true)
  remember(SAVED, null)
}
