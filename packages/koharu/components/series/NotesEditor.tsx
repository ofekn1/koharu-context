'use client'

import { useState } from 'react'

import { call } from '@/lib/backend'
import { commands, type Series } from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import { Switch } from '@koharu/ui/components/switch'
import { Textarea } from '@koharu/ui/components/textarea'

import { refreshSeries, useDraft } from './api'
import { optional } from './format'

type Notes = { synopsis: string; notes: string; style: string }

/** Where a series without style rules starts: a rule for each thing a reader notices, on the
 * usual choice, so the user edits rather than writes from nothing. One rule a line, as Send reads it. */
export const STYLE_TEMPLATE = `- Honorifics: drop -san, -kun and -chan; keep -sama as "Lady" or "Lord" where it marks rank.
- Names: given name first, spelled as in Characters & Terms.
- Swearing: as strong as the Japanese, no stronger.
- Spelling: US.
- Ellipses: three dots, "...".
- SFX: short English sound words (rumble, thud, ba-dump), never romanized Japanese.
- Speech: everyday English with contractions; keep each character's voice (formal, rough, childish).`

/** The series notes, the mock-up's "Bible": a synopsis, general notes and style rules. With the
 * series' switch on, Send gets the summary, the notes and the style rules, never the synopsis.
 * Off by default: what's here then steers every line. */
export function NotesEditor({ series }: { series: Series }) {
  // Kept under the series home's drafts, so leaving the tab loses nothing.
  const [draft, setDraft] = useDraft<Notes>(`notes:${series.series}`)
  const saved = {
    synopsis: series.synopsis ?? '',
    notes: series.notes ?? '',
    style: series.style ?? '',
  }
  const { synopsis, notes, style } = draft ?? saved
  const dirty = draft !== undefined
  const [saving, setSaving] = useState(false)
  const [switching, setSwitching] = useState(false)
  const sent = series.send_series_text ?? false
  const edit = (change: Partial<Notes>) =>
    setDraft((current) => ({ ...(current ?? saved), ...change }))

  const save = async () => {
    setSaving(true)
    try {
      await call(
        commands.saveSeriesDetails,
        series.series,
        series.title ?? series.series,
        series.summary,
        optional(synopsis),
        optional(notes),
        optional(style),
      )
      await refreshSeries(series.series)
      setDraft(() => undefined)
    } catch {
      // The error toast says why; the text stays as typed.
    } finally {
      setSaving(false)
    }
  }

  const turn = async (on: boolean) => {
    setSwitching(true)
    try {
      await call(commands.setSeriesTextSent, series.series, on)
      await refreshSeries(series.series)
    } catch {
      // The error toast says why.
    } finally {
      setSwitching(false)
    }
  }

  return (
    <div className='grid gap-4'>
      <div className='grid gap-2 rounded-lg bg-foreground/[0.04] p-3'>
        <label className='flex items-center justify-between gap-3 text-[12px] font-medium'>
          Send the summary, notes and style rules
          <Switch
            checked={sent}
            disabled={switching || dirty}
            onCheckedChange={(on) => void turn(on)}
            aria-label='Send the summary, notes and style rules'
          />
        </label>
        <p className='text-[10px] leading-4 text-muted-foreground'>
          {sent
            ? 'On: every Send of this series reads them, and every line follows them. Keep them right for the chapters you send.'
            : 'Off: Send gets only the characters and terms. Turn it on once the summary, notes and style rules are ready.'}
          {dirty && ' Save or discard your changes first.'}
        </p>
        <ul className='list-disc pl-4 text-[10px] leading-4 text-muted-foreground'>
          <li>
            Summary (in Series details): two or three sentences of who and where, nothing past the
            chapters you send.
          </li>
          <li>
            Notes: only what holds for every chapter, such as the official English, names to keep
            and a word&apos;s set translation. Not reminders or to-dos.
          </li>
          <li>Style rules: one rule a line. Each one changes every line Send writes.</li>
        </ul>
      </div>
      <label className='grid gap-1.5 text-[11px] font-medium'>
        Synopsis
        <Textarea
          value={synopsis}
          onChange={(event) => edit({ synopsis: event.target.value })}
          placeholder='What the series is about, and where the story is up to.'
          className='min-h-28 text-[12px] leading-5'
        />
        <span className='text-[10px] font-normal text-muted-foreground'>
          For you only: it runs ahead of most chapters, so Send never gets it.
        </span>
      </label>
      <label className='grid gap-1.5 text-[11px] font-medium'>
        Notes
        <Textarea
          value={notes}
          onChange={(event) => edit({ notes: event.target.value })}
          placeholder='The official English, names to keep, translation choices to keep.'
          className='min-h-32 text-[12px] leading-5'
        />
      </label>
      <div className='grid gap-1.5 text-[11px] font-medium'>
        <div className='flex items-center justify-between gap-2'>
          <label htmlFor={`style-${series.series}`}>Style rules</label>
          {!style.trim() && (
            <Button
              variant='outline'
              size='sm'
              className='h-6 text-[10px]'
              onClick={() => edit({ style: STYLE_TEMPLATE })}
            >
              Start from the template
            </Button>
          )}
        </div>
        <Textarea
          id={`style-${series.series}`}
          value={style}
          onChange={(event) => edit({ style: event.target.value })}
          placeholder='One rule a line: honorifics, names, swearing, spelling, ellipses, SFX and speech.'
          className='min-h-36 font-mono text-[11px] leading-5'
        />
        {style === STYLE_TEMPLATE && (
          <span className='text-[10px] font-normal text-muted-foreground'>
            The template, as is: change what doesn&apos;t fit this series before you save.
          </span>
        )}
      </div>
      <div className='flex items-center justify-end gap-2'>
        {dirty && (
          <span className='mr-auto text-[10px] text-muted-foreground'>Unsaved changes</span>
        )}
        <Button
          variant='outline'
          size='sm'
          className='text-[11px]'
          onClick={() => setDraft(() => undefined)}
          disabled={!dirty || saving}
        >
          Discard
        </Button>
        <Button
          size='sm'
          className='text-[11px]'
          onClick={() => void save()}
          disabled={!dirty || saving}
        >
          {saving ? 'Saving…' : dirty ? 'Save notes' : 'Saved'}
        </Button>
      </div>
    </div>
  )
}
