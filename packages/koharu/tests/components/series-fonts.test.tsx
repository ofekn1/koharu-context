import { QueryClientProvider } from '@tanstack/react-query'
import { render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, expect, it, vi } from 'vitest'

import { FontsEditor } from '@/components/series/FontsEditor'
import { queryClient } from '@/lib/queries'
import { commands, type ChapterState, type Series } from '@koharu/bridge/protocol'

const series = {
  schema_version: 6,
  series: 'test-series',
  title: 'Test series',
  summary: null,
  synopsis: null,
  notes: null,
  cover: null,
  chapters: [],
  characters: [],
  terms: [],
} as unknown as Series

function chapter(id: string, fonts: ChapterState['fonts']): ChapterState {
  return { id, fonts } as ChapterState
}

describe('the series Fonts tab', () => {
  it('starts an empty series from the suggested fonts, saved at once', async () => {
    const user = userEvent.setup()
    vi.spyOn(commands, 'getFonts').mockResolvedValue([])
    const save = vi.spyOn(commands, 'setSeriesFonts').mockResolvedValue(null)
    render(
      <QueryClientProvider client={queryClient}>
        <FontsEditor series={series} chapters={[chapter('ch01', null)]} />
      </QueryClientProvider>,
    )
    expect(screen.getByText('No fonts yet')).toBeInTheDocument()
    await user.click(screen.getByRole('button', { name: 'Start from the suggested fonts' }))
    await waitFor(() =>
      expect(save).toHaveBeenCalledWith(
        'test-series',
        expect.objectContaining({
          dialogue: { font: 'CCWildWords' },
          thought: { font: 'Anime Ace 3 BB', style: 'italic' },
          offpanel: null,
        }),
      ),
    )
  })

  it('lists which chapters are on the fonts and which keep older ones', () => {
    vi.spyOn(commands, 'getFonts').mockResolvedValue([])
    const fonts = { dialogue: { font: 'CCWildWords' } }
    render(
      <QueryClientProvider client={queryClient}>
        <FontsEditor
          series={{ ...series, fonts }}
          chapters={[
            chapter('ch01', fonts),
            chapter('ch02', null),
            chapter('ch03', { dialogue: { font: 'Komika' } }),
          ]}
        />
      </QueryClientProvider>,
    )
    expect(screen.getByTestId('fonts-current')).toHaveTextContent('ch01')
    expect(screen.getByTestId('fonts-older')).toHaveTextContent('ch02, ch03')
  })
})
