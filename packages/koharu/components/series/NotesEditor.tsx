'use client'

import { ArrowRight, EyeOff, Lock } from 'lucide-react'
import { useState } from 'react'

import { call } from '@/lib/backend'
import { commands, type Series } from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import { Switch } from '@koharu/ui/components/switch'
import { Textarea } from '@koharu/ui/components/textarea'
import { cn } from '@koharu/ui/lib/utils'

import { refreshSeries, useDraft } from './api'
import { optional } from './format'

type Notes = { synopsis: string; summary: string; notes: string; style: string }

/** Where a series without style rules starts: a rule for each thing a reader notices, on the
 * usual choice, so the user edits rather than writes from nothing. One rule a line, as Send reads it. */
export const STYLE_TEMPLATE = `- Honorifics: drop -san, -kun and -chan; keep -sama as "Lady" or "Lord" where it marks rank.
- Names: given name first, spelled as in Characters & Terms.
- Swearing: as strong as the Japanese, no stronger.
- Spelling: US.
- Ellipses: three dots, "...".
- SFX: short English sound words (rumble, thud, ba-dump), never romanized Japanese.
- Speech: everyday English with contractions; keep each character's voice (formal, rough, childish).`

/** The summary field's element ID, so the header's *Write one* can take the user straight to it. */
export const summaryField = (series: string) => `summary-${series}`

/** Saves the notes as edited. The title is saved apart, so a rename since the edit began stays. */
async function saveNotes(id: string, { summary, synopsis, notes, style }: Notes): Promise<void> {
  await call(
    commands.saveSeriesNotes,
    id,
    optional(summary),
    optional(synopsis),
    optional(notes),
    optional(style),
  )
  await refreshSeries(id)
}

/** Whether Send reads a field while the series' switch is in this position, beside its label. */
function SentTag({ sent }: { sent: boolean }) {
  return sent ? (
    <span className='inline-flex h-4 items-center gap-1 rounded-full bg-emerald-500/12 px-1.5 text-[9px] font-medium text-emerald-700 dark:text-emerald-300'>
      <ArrowRight className='size-2.5' aria-hidden />
      Sent
    </span>
  ) : (
    <span className='inline-flex h-4 items-center rounded-full border border-dashed border-border px-1.5 text-[9px] font-medium text-muted-foreground'>
      Not sent while off
    </span>
  )
}

/** The series notes, the mock-up's "Bible": the summary, translation notes, style rules and
 * personal notes. With the series' switch on, Send gets the first three; never the personal notes,
 * which run ahead of the chapters. Off by default: what's here then steers every line. The summary
 * is edited here only, beside that switch; the series header shows it as saved. `series.json` keeps
 * its own names for two of them: `notes` is Translation notes and `synopsis` is Personal notes. */
export function NotesEditor({ series }: { series: Series }) {
  // Kept under the series home's drafts, so leaving the tab loses nothing.
  const [draft, setDraft] = useDraft<Notes>(`notes:${series.series}`, {
    series: series.series,
    editor: 'Series notes',
    save: (notes) => saveNotes(series.series, notes),
  })
  const saved = {
    synopsis: series.synopsis ?? '',
    summary: series.summary ?? '',
    notes: series.notes ?? '',
    style: series.style ?? '',
  }
  const { synopsis, summary, notes, style } = draft ?? saved
  const dirty = draft !== undefined
  const [saving, setSaving] = useState(false)
  const [switching, setSwitching] = useState(false)
  const sent = series.send_series_text ?? false
  const edit = (change: Partial<Notes>) =>
    setDraft((current) => ({ ...(current ?? saved), ...change }))

  const save = async () => {
    setSaving(true)
    try {
      await saveNotes(series.series, { summary, synopsis, notes, style })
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
          Send the summary, translation notes and style rules
          <Switch
            checked={sent}
            disabled={switching || dirty}
            onCheckedChange={(on) => void turn(on)}
            aria-label='Send the summary, translation notes and style rules'
          />
        </label>
        <p className='text-[10px] leading-4 text-muted-foreground'>
          {sent
            ? 'On: every Send of this series reads them, and every line follows them. Keep them right for the chapters you send.'
            : 'Off: Send gets only the characters and terms. Turn it on once the summary, translation notes and style rules are ready.'}
          {dirty && ' Save or discard your changes first.'}
        </p>
        <ul className='list-disc pl-4 text-[10px] leading-4 text-muted-foreground'>
          <li>
            Summary: two or three sentences of who and where, nothing past the chapters you send.
          </li>
          <li>
            Translation notes: only what holds for every chapter, such as the official English,
            names to keep and a word&apos;s set translation. Reminders and to-dos go in Personal
            notes.
          </li>
          <li>Style rules: one rule a line. Each one changes every line Send writes.</li>
        </ul>
      </div>
      <label className='grid gap-1.5 text-[11px] font-medium'>
        <span className='flex items-center gap-2'>
          Summary
          <SentTag sent={sent} />
        </span>
        <Textarea
          id={summaryField(series.series)}
          value={summary}
          onChange={(event) => edit({ summary: event.target.value })}
          placeholder='A few lines about the series, shown beside its cover.'
          className='min-h-28 text-[12px] leading-5'
        />
        <span className='text-[10px] font-normal text-muted-foreground'>
          Shown beside the cover.
        </span>
      </label>
      <label className='grid gap-1.5 text-[11px] font-medium'>
        <span className='flex items-center gap-2'>
          Translation notes
          <SentTag sent={sent} />
        </span>
        <Textarea
          value={notes}
          onChange={(event) => edit({ notes: event.target.value })}
          placeholder='The official English, names to keep, translation choices to keep.'
          className='min-h-32 text-[12px] leading-5'
        />
      </label>
      <div className='grid gap-1.5 text-[11px] font-medium'>
        <div className='flex items-center justify-between gap-2'>
          <span className='flex items-center gap-2'>
            <label htmlFor={`style-${series.series}`}>Style rules</label>
            <SentTag sent={sent} />
          </span>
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
      <div className='mt-2 grid gap-3 border-t border-border pt-4'>
        <div className='grid gap-1'>
          <span className='flex items-center gap-2 text-[12px] font-semibold'>
            <Lock className='size-3.5 text-muted-foreground' aria-hidden />
            Only for you
          </span>
          <p className='text-[10px] leading-4 text-muted-foreground'>
            Send never reads what&apos;s here, with the switch on or off, so it can run ahead of the
            chapters you translate.
          </p>
        </div>
        <label className='grid gap-1.5 text-[11px] font-medium'>
          <span className='flex items-center gap-2'>
            Personal notes
            <span className='inline-flex h-4 items-center gap-1 rounded-full border border-border px-1.5 text-[9px] font-medium text-muted-foreground'>
              <EyeOff className='size-2.5' aria-hidden />
              Never sent
            </span>
          </span>
          <Textarea
            value={synopsis}
            onChange={(event) => edit({ synopsis: event.target.value })}
            placeholder='Anything for yourself: where the story goes, later chapters too, reminders and to-dos.'
            className='min-h-28 text-[12px] leading-5'
          />
        </label>
      </div>
      {/* While unsaved, the row sticks to the window's bottom as Characters & Terms' does, so Save
          is in view from any field. */}
      <div
        className={cn(
          'flex items-center justify-end gap-2',
          dirty && 'sticky bottom-0 border-t border-border/70 bg-[var(--surface-canvas)] py-3',
        )}
      >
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
