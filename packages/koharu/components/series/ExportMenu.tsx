'use client'

import { Check, ChevronDown } from 'lucide-react'
import type { ComponentProps, ReactNode } from 'react'

import { Button } from '@koharu/ui/components/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@koharu/ui/components/dropdown-menu'
import { cn } from '@koharu/ui/lib/utils'

import { archives, folders, useLastChoice, useSeriesExport, type Choice } from './export'

/** What a series' chapters can be exported as, with the last choice checked: the inside of the
 * chapter list's menus and of the open chapter's File → Export. */
export function ExportChoices({ series, chapters }: { series: string; chapters: string[] }) {
  const { run, exporting } = useSeriesExport()
  const last = useLastChoice(series)
  const items = (choices: Choice[]) =>
    choices.map((choice) => (
      <DropdownMenuItem
        key={choice.label}
        className='text-[11px]'
        aria-current={choice === last ? 'true' : undefined}
        disabled={exporting}
        onClick={() => run(series, chapters, choice)}
      >
        {choice.label}
        {choice === last && <Check className='ml-auto size-3.5' aria-hidden='true' />}
      </DropdownMenuItem>
    ))
  return (
    <>
      <DropdownMenuGroup>
        <DropdownMenuLabel className='text-[10px]'>One file</DropdownMenuLabel>
        {items(archives)}
      </DropdownMenuGroup>
      <DropdownMenuSeparator />
      <DropdownMenuGroup>
        <DropdownMenuLabel className='text-[10px]'>A folder</DropdownMenuLabel>
        {items(folders)}
      </DropdownMenuGroup>
    </>
  )
}

/** The chapter list's export button. Before a series' first export it opens the choices; after it,
 * a click exports as the last time, and the arrow beside it opens the choices. */
export function ExportButton({
  series,
  chapters,
  label,
  children,
  ...button
}: {
  series: string
  chapters: string[]
  /** What it exports, for its title and the arrow's. */
  label: string
  children: ReactNode
} & Omit<ComponentProps<typeof Button>, 'children' | 'onClick' | 'title'>) {
  const { run } = useSeriesExport()
  const last = useLastChoice(series)
  const choices = (
    <DropdownMenuContent align='end' className='min-w-40'>
      <ExportChoices series={series} chapters={chapters} />
    </DropdownMenuContent>
  )
  if (!last) {
    return (
      <DropdownMenu>
        <DropdownMenuTrigger
          render={
            <Button type='button' {...button} title={label}>
              {children}
            </Button>
          }
        />
        {choices}
      </DropdownMenu>
    )
  }
  // With borders, the halves share the one between them, so they read as one button.
  const bordered = button.variant === 'outline'
  return (
    <span className='flex shrink-0 items-center'>
      <Button
        type='button'
        {...button}
        className={cn(button.className, bordered && 'rounded-r-none focus-visible:z-10')}
        title={`${label} as ${last.label}`}
        onClick={() => run(series, chapters, last)}
      >
        {children}
      </Button>
      <DropdownMenu>
        <DropdownMenuTrigger
          render={
            <Button
              type='button'
              {...button}
              size='icon-sm'
              className={cn(
                button.className,
                'px-0',
                bordered ? '-ml-px w-6 rounded-l-none focus-visible:z-10' : 'w-4',
              )}
              aria-label={`${label} as…`}
              title={`${label} as…`}
            >
              <ChevronDown className='size-3' />
            </Button>
          }
        />
        {choices}
      </DropdownMenu>
    </span>
  )
}
