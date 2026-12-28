import { useRef } from 'react'

import {
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
} from '@koharu/ui/components/context-menu'
import { Tooltip, TooltipContent, TooltipTrigger } from '@koharu/ui/components/tooltip'

import { ResizeEdge } from '../controls/ResizeEdge'
import { saveSizes, setSize, useSizes } from '../controls/sizes'

/** A column with its width until it's dragged. One with no width takes what the others leave. */
export type Column = { label: string; width?: number; fixed?: boolean; tip?: string }

const NARROWEST = 56
const WIDEST = 640
/** The least the column with no width keeps, before the table scrolls sideways. */
const LEFTOVER = 160
/** What a cell's box takes around its text: its padding, its borders and the caret. */
const AROUND = 16
/** The arrow a select draws beside its text. */
const ARROW = 20

/** A table that fills its place, whose columns drag by their edges. A drag takes from the column
 * with no width, so the columns after that one have their edge on the left. Rows are `children`, so
 * a drag redraws the widths alone. */
export function SizedTable({
  name,
  columns,
  children,
}: {
  name: string
  columns: Column[]
  children: React.ReactNode
}) {
  const sizes = useSizes()
  const width = (column: Column) =>
    column.width && ((!column.fixed && sizes[`${name}.${column.label}`]) || column.width)
  const leftover = columns.findIndex((column) => !column.width)
  const parts = columns.map((column) => `${name}.${column.label}`)
  const reset = () => {
    for (const part of parts) setSize(part, null)
    saveSizes()
  }
  return (
    <div className='overflow-x-auto'>
      <table
        className='w-full table-fixed border-separate border-spacing-0'
        style={{ minWidth: columns.reduce((sum, each) => sum + (width(each) ?? LEFTOVER), 0) }}
      >
        <colgroup>
          {columns.map((column) => (
            <col key={column.label} style={{ width: width(column) }} />
          ))}
        </colgroup>
        <thead>
          <tr>
            {columns.map((column, index) => (
              <Head
                key={column.label}
                column={column}
                part={parts[index]!}
                edge={index < leftover ? 'right' : 'left'}
                onReset={parts.some((part) => sizes[part]) ? reset : undefined}
              />
            ))}
          </tr>
        </thead>
        {children}
      </table>
    </div>
  )
}

function Head({
  column: { label, tip, width, fixed },
  part,
  edge,
  onReset,
}: {
  column: Column
  part: string
  edge: 'left' | 'right'
  /** Puts all the table's columns back, when one has a width of its own. */
  onReset?: () => void
}) {
  const own = useSizes((sizes) => sizes[part])
  const head = useRef<HTMLTableCellElement>(null)
  const fit = () => {
    const fitted = Math.min(WIDEST, Math.max(NARROWEST, widest(head.current!)))
    setSize(part, fitted === width ? null : fitted)
  }
  return (
    <th
      ref={head}
      className='relative px-1.5 pb-1.5 text-left text-[10px] font-medium text-muted-foreground'
    >
      {tip ? (
        <Tooltip>
          <TooltipTrigger
            render={
              <span className='cursor-help underline decoration-muted-foreground/50 decoration-dotted underline-offset-2' />
            }
          >
            {label}
          </TooltipTrigger>
          <TooltipContent className='text-[11px] leading-4'>{tip}</TooltipContent>
        </Tooltip>
      ) : (
        label
      )}
      {width && !fixed && (
        <ResizeEdge
          part={part}
          label={`Resize ${label}`}
          edge={edge}
          initial={width}
          min={NARROWEST}
          max={WIDEST}
          onFit={fit}
          menu={
            <ContextMenuContent>
              <ContextMenuItem
                className='text-[11px]'
                disabled={own === undefined}
                onClick={() => {
                  setSize(part, null)
                  saveSizes()
                }}
              >
                Default width
              </ContextMenuItem>
              <ContextMenuItem
                className='text-[11px]'
                onClick={() => {
                  fit()
                  saveSizes()
                }}
              >
                Fit the widest entry
              </ContextMenuItem>
              <ContextMenuSeparator />
              <ContextMenuItem className='text-[11px]' disabled={!onReset} onClick={onReset}>
                Reset this table&apos;s columns
              </ContextMenuItem>
            </ContextMenuContent>
          }
        />
      )}
    </th>
  )
}

/** The width that shows a column's widest entry, or its heading, whole. The texts are laid out
 * apart, in their own font and language, since a field doesn't say how wide its text is. */
function widest(head: HTMLTableCellElement): number {
  const probe = document.createElement('div')
  probe.style.cssText =
    'position:fixed;top:0;left:0;pointer-events:none;visibility:hidden;white-space:pre'
  const lay = (element: Element, text: string, beside = 0) => {
    const { fontStyle, fontWeight, fontSize, fontFamily } = getComputedStyle(element)
    const span = document.createElement('span')
    Object.assign(span.style, { fontStyle, fontWeight, fontSize, fontFamily })
    span.lang = element.closest<HTMLElement>('[lang]')?.lang ?? ''
    span.textContent = text
    probe.append(span, document.createElement('br'))
    return { span, beside }
  }
  const texts = [lay(head, head.textContent)]
  for (const row of head.closest('table')?.tBodies[0]?.rows ?? []) {
    const cell = row.cells[head.cellIndex]
    const field = cell?.querySelector('input, select')
    if (field instanceof HTMLInputElement) texts.push(lay(field, field.value || field.placeholder))
    else if (field instanceof HTMLSelectElement)
      texts.push(lay(field, field.selectedOptions[0]?.text ?? '', ARROW))
    else if (cell) texts.push(lay(cell, cell.textContent))
  }
  document.body.append(probe)
  const widths = texts.map(({ span, beside }) => span.getBoundingClientRect().width + beside)
  probe.remove()
  return Math.ceil(Math.max(...widths)) + AROUND
}
