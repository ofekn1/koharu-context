'use client'

// Fork: the gallery's switch and Settings → Gallery, where the user signs in to a site on its own
// page, in a window of its own, so Koharu never sees the password. What they sign in to there,
// the site readers' requests carry. Upstream's page is `GalleryPreferences.tsx` at 1cc47386; this
// one follows the fork's mockups, and says so where a site can't name who is signed in.

import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { CircleCheck, LoaderCircle } from 'lucide-react'
import { useState } from 'react'

import { feature } from '@/components/preferences/features'
import { PreferencePage, PreferenceSection } from '@/components/preferences/PreferenceFields'
import { call } from '@/lib/backend'
import { commands, type Site } from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'

/** The Gallery switch. It's Koharu's saved setting, since Chromium reads it when Koharu starts to
 * decide whether it may reach any host but Koharu's own. */
export const gallery = feature({
  key: 'gallery',
  saved: {
    read: () => commands.getGallery().then((status) => status.on),
    write: (on) => call(commands.setGallery, on),
  },
  title: 'Gallery: chapters from manga sites',
  does: 'adds',
  appears:
    "the Gallery at the top of the series list, to search the sites and start a series from one, Add chapter's From a site, a series' ⋯ menu's Link to a site, a linked series' site chapters, and Settings → Gallery, to sign in to a site",
  on: false,
  off: "There's no Gallery in the series list, Add chapter has no From a site, a series home has no site link and lists no site chapters, there's no Gallery page in Settings, no site is asked anything, and Koharu's browser reaches only Koharu itself. Turned on, its sign-in windows reach the sites from the next start.",
})

const statusKey = ['gallery', 'status'] as const
const sitesKey = ['gallery', 'sites'] as const
const accountKey = (site: string) => ['gallery', 'account', site] as const

export function GalleryPreferences() {
  const status = useQuery({ queryKey: statusKey, queryFn: () => call(commands.getGallery) }).data
  const sites = useQuery({ queryKey: sitesKey, queryFn: () => call(commands.listSites) }).data
  if (!status || !sites) return <p className='py-10 text-[12px] text-muted-foreground'>Loading…</p>
  const withSignIn = sites.filter((site) => site.signIn)
  const without = sites.filter((site) => !site.signIn)
  return (
    <PreferencePage
      title='Gallery'
      description="Sign in to a site to add what your account can read, such as chapters you bought. You sign in on the site's own page, in a window of its own; Koharu never sees your password."
    >
      {!status.online && (
        <p className='rounded-lg border border-border/80 px-4 py-3 text-[12px] leading-5'>
          Restart Koharu to sign in. Its browser reaches the sites only from the start after the
          Gallery was turned on.
        </p>
      )}
      <PreferenceSection title='Sites with a sign-in'>
        {withSignIn.map((site) => (
          <SiteRow key={site.id} site={site} online={status.online} />
        ))}
      </PreferenceSection>
      <section>
        <h3 className='mb-1.5 text-[12px] font-semibold'>No sign-in needed</h3>
        <p className='text-[12px] leading-5 text-muted-foreground'>
          {without.map((site) => site.name).join(' · ')}
        </p>
      </section>
    </PreferencePage>
  )
}

function SiteRow({ site, online }: { site: Site; online: boolean }) {
  const queryClient = useQueryClient()
  const account = useQuery({
    queryKey: accountKey(site.id),
    queryFn: () => call(commands.getAccount, site.id),
    enabled: site.namesAccount,
    retry: false,
  })
  // A site that can't name the account can't say it's gone either, so its row says so itself.
  const [signedOut, setSignedOut] = useState(false)
  const settled = () => queryClient.invalidateQueries({ queryKey: accountKey(site.id) })
  // Answers once the site's window closes, signed in or not.
  const signIn = useMutation({
    mutationFn: () => call(commands.signInSite, site.id),
    onMutate: () => setSignedOut(false),
    onSettled: settled,
  })
  const signOut = useMutation({
    mutationFn: () => call(commands.signOutSite, site.id),
    onSuccess: () => setSignedOut(true),
    onSettled: settled,
  })
  const busy = signIn.isPending || signOut.isPending
  const name = account.data

  let state: React.ReactNode
  if (signIn.isPending) state = 'Signing in, in its window…'
  else if (!site.namesAccount)
    state = signedOut ? 'Signed out' : "Koharu can't see who's signed in here"
  else if (account.isPending) state = <LoaderCircle className='size-3.5 animate-spin' />
  else if (account.isError) state = "Couldn't check who's signed in"
  else if (name)
    state = (
      <span className='flex min-w-0 items-center gap-1.5'>
        <CircleCheck className='size-3.5 shrink-0 text-primary' />
        <span className='truncate' title={name}>
          Signed in as {name}
        </span>
      </span>
    )
  else state = 'Not signed in'

  // A site that names the account offers the one that fits; one that can't offers both.
  const offersSignIn = !site.namesAccount || !name
  const offersSignOut = !site.namesAccount || Boolean(name)
  return (
    <div className='flex min-h-14 items-center gap-3 py-2.5'>
      <p className='flex-1 text-[12px] font-medium'>{site.name}</p>
      <span className='min-w-0 text-[11px] text-muted-foreground'>{state}</span>
      {signIn.isPending ? (
        <Button
          variant='outline'
          size='sm'
          className='h-8 text-[11px]'
          onClick={() => void call(commands.closeSignIn, site.id).catch(() => undefined)}
        >
          Cancel
        </Button>
      ) : (
        <>
          {offersSignIn && (
            <Button
              variant='outline'
              size='sm'
              className='h-8 text-[11px]'
              disabled={busy || !online}
              onClick={() => signIn.mutate()}
            >
              Sign in
            </Button>
          )}
          {offersSignOut && (
            <Button
              variant='outline'
              size='sm'
              className='h-8 text-[11px]'
              disabled={busy}
              aria-label={`Sign out of ${site.name}`}
              onClick={() => signOut.mutate()}
            >
              Sign out
            </Button>
          )}
        </>
      )}
    </div>
  )
}
