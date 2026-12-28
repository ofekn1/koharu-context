import { QueryClientProvider } from '@tanstack/react-query'
import { cleanup, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { GalleryPage } from '@/components/gallery/GalleryPage'
import { useSeriesHome } from '@/components/series/api'
import { queryClient } from '@/lib/queries'
import {
  commands,
  type SeriesOverview,
  type SeriesSummary,
  type SiteListing,
} from '@koharu/bridge/protocol'

const HERE = 'https://second.example/series/9'
const THERE = 'https://first.example/series/1'

function summary(change: Partial<SeriesSummary>): SeriesSummary {
  return {
    id: 'rain-witch',
    title: 'The Rain Shelter Witch',
    chapters: 14,
    cover: null,
    error: null,
    site: 'First Site',
    site_url: THERE,
    ...change,
  }
}

function listed(site: string, title: string): SiteListing {
  return { kind: 'listed', site, title, cover: null, series: true, pasted: null, chapters: [] }
}

/** Shows the gallery where it was left, with `series` in Koharu and the second site's series
 * called `title`. */
function show(title: string, series: SeriesSummary[]) {
  vi.spyOn(commands, 'listSites').mockResolvedValue([])
  vi.spyOn(commands, 'listSeries').mockResolvedValue(series)
  vi.spyOn(commands, 'listSiteChapters').mockImplementation(async (url) =>
    url === THERE ? listed('First Site', '雨宿りの魔女') : listed('Second Site', title),
  )
  render(
    <QueryClientProvider client={queryClient}>
      <GalleryPage />
    </QueryClientProvider>,
  )
}

/** Opens the second site's page of a series it calls `title`, with `series` in Koharu. */
async function open(title: string, ...series: SeriesSummary[]) {
  const user = userEvent.setup()
  show(title, series)
  // The search box keeps its text between openings.
  await user.clear(screen.getByRole('textbox'))
  await user.type(screen.getByRole('textbox'), `${HERE}{Enter}`)
  await screen.findByRole('heading', { name: title })
  return user
}

const box = () => screen.queryByText('You may have this already: The Rain Shelter Witch')

beforeEach(() => {
  queryClient.clear()
  // jsdom has none, and a cover waits for it to come into view.
  vi.stubGlobal(
    'IntersectionObserver',
    class {
      observe() {}
      disconnect() {}
    },
  )
})

afterEach(async () => {
  // The page keeps what it had open for the next time it shows.
  await userEvent.click(screen.getByRole('button', { name: 'Back' }))
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe("a site's series page, for a series you have from another site", () => {
  it('says so by the title its own site gives it, and opens it', async () => {
    const user = await open('雨宿り の魔女！', summary({}))
    await waitFor(() => expect(box()).toBeInTheDocument())
    expect(
      screen.getByText('Same title on First Site, with 14 chapters in Koharu.'),
    ).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Switch its site…' })).toBeInTheDocument()
    // A second copy can still be made.
    expect(screen.getByRole('button', { name: 'New series from this' })).toBeEnabled()
    await user.click(screen.getByRole('button', { name: 'Open it' }))
    expect(useSeriesHome.getState().selected).toBe('rain-witch')
  })

  it('knows a series with no site by its own title, and offers to link it', async () => {
    await open('The Rain Shelter Witch', summary({ site: null, site_url: null, chapters: 1 }))
    await waitFor(() => expect(box()).toBeInTheDocument())
    expect(screen.getByText('Same title, with 1 chapter in Koharu.')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Link it to this site…' })).toBeInTheDocument()
  })

  it('asks each linked site once, and none when a title in Koharu matches', async () => {
    const warned = vi.spyOn(console, 'warn').mockImplementation(() => undefined)
    const unlinked = { site: null, site_url: null }
    const others = [
      summary({ id: 'cook', title: 'The Lighthouse Cook', ...unlinked }),
      summary({ id: 'baker', title: 'The Harbor Baker', ...unlinked }),
    ]
    const all = [...others, summary({}), summary({ id: 'copy', title: 'A Copy' })]
    // Left open and shown again with nothing asked yet, so the first page's asks don't count.
    const again = async (title: string) => {
      cleanup()
      queryClient.clear()
      vi.mocked(commands.listSiteChapters).mockClear()
      show(title, all)
      await screen.findByRole('heading', { name: title })
    }
    const asked = () => vi.mocked(commands.listSiteChapters).mock.calls.map(([url]) => url)

    await open('雨宿りの魔女', ...all)
    await again('雨宿りの魔女')
    await waitFor(() => expect(box()).toBeInTheDocument())
    expect(asked()).toEqual([HERE, THERE])

    await again('The Harbor Baker')
    await screen.findByText('You may have this already: The Harbor Baker')
    expect(asked()).toEqual([HERE])
    expect(warned).not.toHaveBeenCalled()
  })

  it('opens the link window for that series from Switch its site…', async () => {
    vi.spyOn(commands, 'getSeries').mockResolvedValue({
      series: {
        series: 'rain-witch',
        title: 'The Rain Shelter Witch',
        site_url: THERE,
        chapters: [{ id: 'ch01', title: null, project: 'chapters/ch01.khrproj', site_url: null }],
      },
      chapters: [],
    } as unknown as SeriesOverview)
    const user = await open('雨宿りの魔女', summary({}))
    await user.click(await screen.findByRole('button', { name: 'Switch its site…' }))
    const dialog = await screen.findByRole('dialog', { name: 'Change the site link' })
    expect(commands.getSeries).toHaveBeenCalledWith('rain-witch')
    expect(within(dialog).getByRole('textbox')).toHaveValue(HERE)
    expect(await within(dialog).findByText(/0 of your 1 match them/)).toBeInTheDocument()
    await user.click(within(dialog).getByRole('button', { name: 'Cancel' }))
    await waitFor(() => expect(dialog).not.toBeInTheDocument())
  })

  it('says nothing for another series', async () => {
    await open('雨上がりの約束', summary({}))
    // Your list is in by the time it offers a series to link to.
    await screen.findByRole('button', { name: 'Link to a series you have…' })
    expect(box()).not.toBeInTheDocument()
  })

  it('says nothing for the series this page is linked to', async () => {
    await open('雨宿りの魔女', summary({ site_url: HERE }))
    expect(await screen.findByText('In Koharu as The Rain Shelter Witch')).toBeInTheDocument()
    expect(box()).not.toBeInTheDocument()
  })
})
