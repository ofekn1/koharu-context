import type { ChapterState, Series } from '@koharu/bridge/protocol'

/** 2026-10-19 17:50, in local time, whatever the system's locale. */
export function when(milliseconds: number): string {
  const date = new Date(milliseconds)
  const two = (value: number) => String(value).padStart(2, '0')
  return `${date.getFullYear()}-${two(date.getMonth() + 1)}-${two(date.getDate())} ${two(date.getHours())}:${two(date.getMinutes())}`
}

/** What a failed call says, for the screen. */
export function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

export function plural(count: number, word: string): string {
  return `${count} ${word}${count === 1 ? '' : 's'}`
}

/** 231 MB, as Explorer counts them. */
export function megabytes(bytes: number): string {
  return `${Math.max(1, Math.round(bytes / 1048576))} MB`
}

/** A series ID from its title: "Example Series" gives "example-series". Empty for a title with no
 * ASCII letters or digits, such as a Japanese one. */
export function slug(title: string): string {
  let out = ''
  for (const character of title) {
    if (/^[A-Za-z0-9]$/.test(character)) out += character.toLowerCase()
    else if (out && !out.endsWith('-')) out += '-'
  }
  return out.replace(/-+$/, '').slice(0, 64).replace(/-+$/, '')
}

/** The next chNN after the highest one, so ch03 is followed by ch04. */
export function nextChapterId(series: Series): string {
  const numbers = (series.chapters ?? [])
    .map((chapter) => /^ch(\d+)$/.exec(chapter.id)?.[1])
    .filter((number): number is string => number !== undefined)
    .map(Number)
  const next = numbers.length ? Math.max(...numbers) + 1 : 1
  return `ch${String(next).padStart(2, '0')}`
}

export type Badge = {
  label: string
  tone: 'muted' | 'active' | 'done' | 'problem'
  detail?: string
}

/** The step a chapter is on, named as the prototype's series tab names it. */
export function chapterBadge(chapter: ChapterState): Badge {
  switch (chapter.step) {
    case 'missing':
      return { label: 'Project missing', tone: 'problem' }
    case 'unreadable':
      return { label: "Can't read", tone: 'problem', detail: chapter.error ?? undefined }
    case 'no_pages':
      return { label: 'No pages', tone: 'muted' }
    case 'stage1':
      return {
        label: `Stage 1 · ${chapter.stage1_pages}/${chapter.pages} pages`,
        tone: 'active',
        detail: 'Pages are done when every text block has a translation.',
      }
    case 'checking':
      return {
        label: `Checking ${chapter.reviewed}/${chapter.lines}`,
        tone: 'active',
        detail:
          'Stage 1 is done: lines reviewed, of all the text blocks. The check is the OCR, the reading order, the type and Translate; the character tags are optional.',
      }
    case 'writing':
      return {
        label: `Writing · ${chapter.done_lines}/${chapter.send_lines}`,
        tone: 'active',
        detail:
          'A Send is written: lines done, by a Send run, by you or by an agent, of the lines Send sends.',
      }
    case 'written':
      return {
        label: `Written · ${chapter.done_lines}/${chapter.send_lines}`,
        tone: 'done',
        detail: `Every line Send sends is done, by a Send run, by you or by an agent. Cleanup on ${chapter.cleaned_pages} of ${plural(chapter.pages, 'page')}: Lettered once every page with text has it.`,
      }
    case 'lettered':
      return {
        label: 'Lettered',
        tone: 'done',
        detail:
          'Written, and every page with text has its cleanup. Exported once it is exported as it is now.',
      }
    case 'exported':
      return {
        label: 'Exported',
        tone: 'done',
        detail:
          'Lettered, and its last export is of the chapter as it is now. An edit since puts it back to Lettered.',
      }
  }
}

/** "Comma, separated" lists, as the prototype edits them. A Japanese comma separates too. */
export function splitList(text: string): string[] {
  return text
    .split(/[,、]/)
    .map((item) => item.trim())
    .filter(Boolean)
}

export function optional(text: string): string | null {
  const trimmed = text.trim()
  return trimmed ? trimmed : null
}
