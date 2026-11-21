'use client'

import { BookOpen, MessagesSquare, SlidersHorizontal } from 'lucide-react'
import { useEffect } from 'react'
import { useTranslation } from 'react-i18next'

import { useAskState } from '@/components/ask/ask'
import { AskTab } from '@/components/ask/AskTab'
import { ChapterTab } from '@/components/chapter/ChapterTab'
import { Inspector } from '@/components/editor/Inspector'
import { Button } from '@koharu/ui/components/button'

import { useSidebar } from './sidebar'

// Fork: no Agent tab; the Chapter tab takes its place, and Ask sits beside it.
// The koharu-agent crate stays in the build, unused.
export function RightSidebar() {
  const { t } = useTranslation()
  const { panel, setPanel } = useSidebar()
  // The page outlines the ask's lines only while Ask shows.
  useEffect(() => {
    useAskState.setState({ shown: panel === 'ask' })
  }, [panel])

  return (
    <aside className='flex h-full min-h-0 flex-col bg-[var(--surface-panel)]'>
      <div className='flex h-10 shrink-0 items-center gap-1 border-b border-border/80 px-2.5'>
        <Button
          variant={panel === 'properties' ? 'secondary' : 'ghost'}
          size='sm'
          className='h-7 flex-1 text-[10px]'
          onClick={() => setPanel('properties')}
        >
          <SlidersHorizontal className='size-3' /> {t('agent.properties')}
        </Button>
        <Button
          variant={panel === 'chapter' ? 'secondary' : 'ghost'}
          size='sm'
          className='h-7 flex-1 text-[10px]'
          onClick={() => setPanel('chapter')}
        >
          <BookOpen className='size-3' /> Chapter
        </Button>
        <Button
          variant={panel === 'ask' ? 'secondary' : 'ghost'}
          size='sm'
          className='h-7 flex-1 text-[10px]'
          onClick={() => setPanel('ask')}
        >
          <MessagesSquare className='size-3' /> Ask
        </Button>
      </div>
      <div className={panel === 'ask' ? 'flex min-h-0 flex-1 flex-col' : 'hidden'}>
        <AskTab />
      </div>
      <div className={panel === 'chapter' ? 'flex min-h-0 flex-1 flex-col' : 'hidden'}>
        <ChapterTab />
      </div>
      <div className={panel === 'properties' ? 'min-h-0 flex-1' : 'hidden'}>
        <Inspector />
      </div>
    </aside>
  )
}
