import { QueryClientProvider } from '@tanstack/react-query'
import { act, render, screen } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { ActivityCenter } from '@/components/editor/ActivityCenter'
import { queryClient } from '@/lib/queries'
import { receiveDownload, useKoharuStore } from '@/lib/store'
import translations from '@/public/locales/en-US/translation.json'

const model = {
  id: 1,
  name: 'model.gguf',
  total: 6.8e9,
  state: 'running' as const,
  error: null,
}
const waiting = translations.activity.waitingForConnection

function show() {
  render(
    <QueryClientProvider client={queryClient}>
      <ActivityCenter />
    </QueryClientProvider>,
  )
}

/** A second passes, in which each of `downloads` is told. */
function second(...downloads: Parameters<typeof receiveDownload>[0][]) {
  act(() => downloads.forEach(receiveDownload))
  act(() => void vi.advanceTimersByTime(1000))
}

describe('a download under way', () => {
  beforeEach(() => {
    vi.useFakeTimers()
    useKoharuStore.setState({ downloads: {} })
  })
  afterEach(() => {
    vi.useRealTimers()
  })

  it('gives its speed, the amount done out of the total and the time left', () => {
    receiveDownload({ ...model, completed: 1.4e9 })
    show()
    let completed = 1.4e9
    for (let tick = 0; tick < 4; tick++) second({ ...model, completed: (completed += 10e6) })

    expect(screen.getByText('10.0 MB/s')).toBeInTheDocument()
    expect(screen.getByText('1.4 GB of 6.8 GB')).toBeInTheDocument()
    // The time left takes the amount's place on its turn.
    expect(screen.getByText('about 9 min left')).toHaveAttribute('aria-hidden', 'true')
    act(() => void vi.advanceTimersByTime(3000))
    second({ ...model, completed: (completed += 10e6) })
    expect(screen.getByText(/left$/)).toHaveAttribute('aria-hidden', 'false')
  })

  it('gives the amount and speed only when the size is not known', () => {
    receiveDownload({ ...model, total: 0, completed: 40e6 })
    show()
    second({ ...model, total: 0, completed: 45e6 })

    expect(screen.getByText('45.0 MB')).toBeInTheDocument()
    expect(screen.getByText('5.0 MB/s')).toBeInTheDocument()
    expect(screen.queryByText(/ of /)).not.toBeInTheDocument()
    expect(screen.queryByText(/left$/)).not.toBeInTheDocument()
  })

  it('waits once nothing arrives, until bytes come again', () => {
    receiveDownload({ ...model, completed: 1.4e9 })
    show()
    let completed = 1.4e9

    second({ ...model, completed: (completed += 3.2e6) })
    expect(screen.queryByText(waiting)).not.toBeInTheDocument()

    for (let idle = 0; idle < 3; idle++) second()
    expect(screen.getByText(waiting)).toBeInTheDocument()

    second({ ...model, completed: (completed += 3.2e6) })
    expect(screen.queryByText(waiting)).not.toBeInTheDocument()
  })

  it('counts the last bytes of a file that finishes beside another', () => {
    const other = { ...model, id: 2, name: 'other.gguf', total: 1e9 }
    receiveDownload({ ...model, completed: 0 })
    receiveDownload({ ...other, completed: 1e9 - 2e6 })
    show()
    second(
      { ...model, completed: 1e6 },
      { ...other, completed: 1e9 },
      { ...other, completed: 0, total: 0, state: 'finished' },
    )
    expect(screen.getByText('3.0 MB/s')).toBeInTheDocument()
  })

  it('leaves out the bytes that never came of a file dropped beside another', () => {
    const other = { ...model, id: 2, name: 'other.gguf', total: 1e9 }
    receiveDownload({ ...model, completed: 0 })
    receiveDownload({ ...other, completed: 0 })
    show()
    // The window is told of a dropped download as finished, short of its last bytes.
    second(
      { ...model, completed: 1e6 },
      { ...other, completed: 2e6 },
      { ...other, completed: 0, total: 0, state: 'finished' },
    )
    expect(screen.getByText('3.0 MB/s')).toBeInTheDocument()
  })

  it('says nothing of speed for a small file, done in a moment', () => {
    receiveDownload({ ...model, name: 'font.ttf', total: 2e6, completed: 0 })
    show()
    second({ ...model, name: 'font.ttf', total: 2e6, completed: 1e6 })
    expect(screen.getByText('font.ttf')).toBeInTheDocument()
    expect(screen.queryByText(/\/s$/)).not.toBeInTheDocument()
  })
})
