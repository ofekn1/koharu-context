'use client'

// Fork: a site that wants a robot check before it lists chapters, as the gallery mockups' chosen
// design words it. The check opens in a window of its own, and once the user has passed it and
// closed the window, the site is asked again by itself.

import { useState } from 'react'

import { call } from '@/lib/backend'
import { commands } from '@koharu/bridge/protocol'
import { cn } from '@koharu/ui/lib/utils'

export function RobotCheck({
  site,
  url,
  onClosed,
  className,
}: {
  site: string
  /** The page the site was asked at, which shows the check. */
  url: string
  /** Asks the site again, once the check's window is closed. */
  onClosed: () => void
  className?: string
}) {
  const [open, setOpen] = useState(false)
  const check = async () => {
    setOpen(true)
    try {
      await call(commands.openSiteCheck, url)
      onClosed()
    } catch {
      // The error toast says why.
    } finally {
      setOpen(false)
    }
  }
  return (
    <p className={cn('text-[11px] text-muted-foreground', className)}>
      {site} wants a robot check before it lists chapters ·{' '}
      <button
        type='button'
        className='underline underline-offset-2 hover:text-foreground disabled:opacity-50'
        onClick={() => void check()}
        disabled={open}
      >
        {open ? 'Waiting for the check window…' : 'Open the check'}
      </button>
    </p>
  )
}
