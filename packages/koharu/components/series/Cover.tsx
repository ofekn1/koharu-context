'use client'

import { useQuery } from '@tanstack/react-query'
import { BookImage } from 'lucide-react'
import { useEffect, useState } from 'react'

import { call } from '@/lib/backend'
import { commands } from '@koharu/bridge/protocol'
import { cn } from '@koharu/ui/lib/utils'

/** A series' cover, or its initials until it has one. `version` changes whenever the cover does. */
export function Cover({
  id,
  title,
  version,
  className,
}: {
  id: string
  title: string
  version: string | null
  className?: string
}) {
  const [source, setSource] = useState<string | null>(null)
  const bytes = useQuery({
    queryKey: ['series-cover', id, version],
    queryFn: async () => new Uint8Array(await call(commands.getSeriesCover, id)),
    enabled: version !== null,
    staleTime: Number.POSITIVE_INFINITY,
  }).data

  useEffect(() => {
    if (!bytes || version === null) {
      setSource(null)
      return
    }
    const url = URL.createObjectURL(new Blob([bytes.buffer as ArrayBuffer], { type: 'image/webp' }))
    setSource(url)
    return () => URL.revokeObjectURL(url)
  }, [bytes, version])

  const initials = title
    .split(/\s+/)
    .filter(Boolean)
    .slice(0, 2)
    .map((word) => [...word][0]?.toUpperCase())
    .join('')

  return (
    <div
      className={cn(
        'relative grid aspect-[2/3] shrink-0 place-items-center overflow-hidden rounded-lg bg-muted text-muted-foreground ring-1 ring-border/70',
        className,
      )}
    >
      {source ? (
        // eslint-disable-next-line @next/next/no-img-element
        <img src={source} alt='' draggable={false} className='size-full object-cover' />
      ) : (
        <span className='grid place-items-center gap-1'>
          <BookImage className='size-[40%] max-h-8 max-w-8 opacity-60' aria-hidden='true' />
          {initials && <span className='text-[10px] font-semibold tracking-wide'>{initials}</span>}
        </span>
      )}
    </div>
  )
}
