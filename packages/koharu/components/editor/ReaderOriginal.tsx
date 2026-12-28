'use client'

import { useQuery } from '@tanstack/react-query'
import { useEffect, useState } from 'react'

import { call } from '@/lib/backend'
import type { CssFrame } from '@/lib/geometry'
import { commands, type PageSummary } from '@koharu/bridge/protocol'

/** A page as it was imported, over the one the canvas letters, while its key is held. An image of
 * the window's own rather than another canvas frame, so the lettered page stays as it is under it
 * and shows again at once. Keyed by the file itself, which no edit changes. */
export function ReaderOriginal({ page, frame }: { page: PageSummary; frame: CssFrame }) {
  const original = useQuery({
    queryKey: ['original-page', page.source_asset],
    queryFn: async () => new Uint8Array(await call(commands.getOriginalPage, page.id)),
    enabled: page.source_asset !== null,
    gcTime: 60_000,
  })
  const [url, setUrl] = useState<string | null>(null)
  useEffect(() => {
    if (!original.data) return
    const made = URL.createObjectURL(new Blob([original.data.buffer]))
    setUrl(made)
    return () => URL.revokeObjectURL(made)
  }, [original.data])
  if (!url) return null
  return (
    // An object URL, which next/image can't load. A photo's turn is ignored, as import ignores it.
    // oxlint-disable-next-line nextjs/no-img-element
    <img
      src={url}
      alt=''
      data-original={page.id}
      className='absolute max-w-none bg-white [image-orientation:none]'
      style={{ left: frame.left, top: frame.top, width: frame.width, height: frame.height }}
    />
  )
}
