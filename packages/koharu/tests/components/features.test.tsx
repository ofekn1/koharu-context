import { QueryClientProvider } from '@tanstack/react-query'
import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, expect, it, vi } from 'vitest'

import { chapterTagsKey } from '@/components/chapter/api'
import { BlockCrop } from '@/components/chapter/BlockCrop'
import { FeaturePreferences } from '@/components/preferences/FeaturePreferences'
import { projectKey, queryClient } from '@/lib/queries'
import { commands, type ChapterTags, type ProjectInfo } from '@koharu/bridge/protocol'

const CROP = 'koharu-fork.feature.review.line-crop'

describe('FeaturePreferences', () => {
  it('groups the features by what off does, and says where each appears and what off loses', () => {
    render(<FeaturePreferences />)
    expect(screen.getByText('Changes what Send sends')).toBeInTheDocument()
    expect(screen.getByText('Only hides')).toBeInTheDocument()
    expect(screen.getByText("Properties, above a line's Japanese")).toBeInTheDocument()
    expect(screen.getByText(/You check OCR against the canvas instead/)).toBeInTheDocument()
    // History is one closed row under the steps, with no switch.
    expect(screen.queryByRole('switch', { name: 'History' })).not.toBeInTheDocument()
  })

  it('keeps a choice that differs from the default', async () => {
    render(<FeaturePreferences />)
    const crop = screen.getByRole('switch', { name: 'Line crop' })
    expect(crop).not.toBeChecked()
    expect(screen.getByRole('switch', { name: 'Stepping filter in Properties' })).not.toBeChecked()

    await userEvent.click(crop)
    expect(crop).toBeChecked()
    expect(localStorage.getItem(CROP)).toBe('on')

    await userEvent.click(crop)
    expect(crop).not.toBeChecked()
    expect(localStorage.getItem(CROP)).toBeNull()
  })

  it('resets every choice, and only offers to while one differs', async () => {
    // Who's who is Koharu's saved setting, not the window's.
    const saved = vi
      .spyOn(commands, 'saveSendSettings')
      .mockImplementation(async (settings) => settings)
    render(<FeaturePreferences />)
    const reset = screen.getByRole('button', { name: 'Reset to defaults' })
    expect(reset).toBeDisabled()

    const tags = screen.getByRole('switch', { name: "Who's who tags" })
    await userEvent.click(tags)
    await userEvent.click(screen.getByRole('switch', { name: 'Line crop' }))
    expect(saved).toHaveBeenLastCalledWith({ whos_who: true })
    expect(reset).toBeEnabled()

    await userEvent.click(reset)
    expect(tags).not.toBeChecked()
    expect(screen.getByRole('switch', { name: 'Line crop' })).not.toBeChecked()
    expect(saved).toHaveBeenLastCalledWith({ whos_who: false })
    expect(localStorage.getItem(CROP)).toBeNull()
    expect(reset).toBeDisabled()
  })

  it("hides and shows the line crop from the crop itself, as the page's switch does", async () => {
    const project = { name: 'chapter', revision: 1, active_page: 'page' } as unknown as ProjectInfo
    const chapter = {
      series: null,
      series_error: null,
      pages: [{ page: 'page', label: '001.jpg', blocks: [{ layer: 'line', page: 'page' }] }],
    } as unknown as ChapterTags
    vi.spyOn(commands, 'getProject').mockResolvedValue(project)
    vi.spyOn(commands, 'getChapterTags').mockResolvedValue(chapter)
    // The crop never arrives: its frame and its control don't wait for it.
    vi.spyOn(commands, 'getBlockCrop').mockReturnValue(new Promise(() => undefined))
    queryClient.setQueryData(projectKey, project)
    queryClient.setQueryData([...chapterTagsKey, project.name, project.revision], chapter)
    render(
      <QueryClientProvider client={queryClient}>
        <FeaturePreferences />
        <BlockCrop layer='line' />
      </QueryClientProvider>,
    )
    const crop = screen.getByRole('switch', { name: 'Line crop' })

    await userEvent.click(screen.getByRole('button', { name: 'Show the line on the page' }))
    expect(crop).toBeChecked()
    expect(localStorage.getItem(CROP)).toBe('on')

    await userEvent.click(screen.getByRole('button', { name: 'Hide the line on the page' }))
    expect(crop).not.toBeChecked()
    expect(localStorage.getItem(CROP)).toBeNull()

    // And the other way: the page's switch brings the crop back.
    await userEvent.click(crop)
    expect(screen.getByRole('button', { name: 'Hide the line on the page' })).toBeInTheDocument()
    await userEvent.click(crop)
  })
})
