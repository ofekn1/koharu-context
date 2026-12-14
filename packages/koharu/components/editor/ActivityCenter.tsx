'use client'

import { useMutationState } from '@tanstack/react-query'
import { CircleAlert, Download, LoaderCircle, Square, X } from 'lucide-react'
import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { call } from '@/lib/backend'
import { usePages } from '@/lib/queries'
import { useKoharuStore } from '@/lib/store'
import { commands, type Download as DownloadState, type Job } from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import { cn } from '@koharu/ui/lib/utils'

/** The bytes from which a download's row says how fast it goes: a model or a runtime package
 * reaches them, and a font or a model's small files, done in a moment, don't. */
const MEASURED = 32e6
/** How long no bytes arrive before the row says it waits for the connection. */
const STALLED = 3000
/** How long the amount done and the time left each stay before the other takes its place. */
const TURN = 6000

export function ActivityCenter() {
  const { t } = useTranslation()
  const jobs = useKoharuStore((state) => state.jobs)
  const downloads = useKoharuStore((state) => state.downloads)
  const dismissDownload = useKoharuStore((state) => state.dismissDownload)
  const activities = useMutationState({
    filters: { status: 'pending' },
    select: (mutation) => ({
      id: mutation.mutationId,
      label: mutation.options.meta?.activity,
    }),
  }).filter(
    (activity): activity is { id: number; label: string } => typeof activity.label === 'string',
  )
  const visibleJobs = Object.values(jobs).filter(
    (job) => job.state === 'running' || job.state === 'failed',
  )
  const runningDownloads = Object.values(downloads).filter(
    (download) => download.state === 'running',
  )
  const failedDownloads = Object.values(downloads).filter((download) => download.state === 'failed')
  const visibleDownloads = [...runningDownloads, ...failedDownloads]
  if (activities.length === 0 && visibleJobs.length === 0 && visibleDownloads.length === 0)
    return null

  return (
    <aside
      aria-label={t('activity.title')}
      className='absolute right-3 bottom-9 z-30 flex w-72 max-w-[calc(100%-1.5rem)] flex-col rounded-2xl border border-border/50 bg-popover shadow-md'
    >
      <div className='border-b px-3 py-2'>
        <span className='text-[10px] font-semibold tracking-[0.1em] uppercase'>
          {t('activity.title')}
        </span>
      </div>
      {activities.map((activity) => (
        <div
          key={activity.id}
          role='status'
          className='grid grid-cols-[1rem_minmax(0,1fr)] items-center gap-x-2.5 border-b p-3 last:border-b-0'
        >
          <LoaderCircle
            className='size-3.5 animate-spin justify-self-center text-primary motion-reduce:animate-none'
            aria-hidden='true'
          />
          <span className='truncate text-[12px] font-medium'>{t(activity.label)}</span>
        </div>
      ))}
      {runningDownloads.length > 0 && <Downloads downloads={runningDownloads} />}
      {failedDownloads.map((download) => (
        <Failure
          key={download.id}
          message={download.error || t('activity.downloadFailed')}
          onDismiss={() => dismissDownload(download.id)}
        />
      ))}
      {visibleJobs.map((job) => (
        <JobItem key={job.id} job={job} />
      ))}
    </aside>
  )
}

/** The downloads under way, as one row, so what it measures carries on as files come and go.
 * Upstream's c7d6fb85. */
function Downloads({ downloads }: { downloads: DownloadState[] }) {
  const { t } = useTranslation()
  const total = downloads.reduce((sum, download) => sum + download.total, 0)
  const completed = downloads.reduce((sum, download) => sum + download.completed, 0)
  const known = downloads.every((download) => download.total > 0)
  const percent = known ? progress(completed, total) : null

  return (
    <div className='border-b p-3 last:border-b-0'>
      <div className='grid grid-cols-[1rem_minmax(0,1fr)_2.25rem_1.5rem] items-start gap-x-2.5'>
        <Download className='mt-0.5 size-3.5 justify-self-center text-primary' />
        <span className='truncate text-[11px]'>
          {downloads.length > 1
            ? t('activity.downloadingFiles', { count: downloads.length })
            : downloads[0].name || t('activity.modelDownload')}
        </span>
        <span className='text-right text-[10px] tabular-nums'>
          {percent !== null ? `${percent}%` : null}
        </span>
        <span aria-hidden='true' />
        <div className='col-start-2 col-end-4'>
          <Progress value={percent} />
          {Math.max(total, completed) >= MEASURED && (
            <DownloadRate completed={completed} total={known ? total : 0} />
          )}
        </div>
      </div>
    </div>
  )
}

/** The line under a download's bar: on the right how fast it goes, and on the left how much is
 * done and how long is left, taking turns. While no bytes arrive it says only that it waits, so a
 * slow download doesn't look like a stuck one. `total` is 0 while the size isn't known. */
function DownloadRate({ completed, total }: { completed: number; total: number }) {
  const { t, i18n } = useTranslation()
  // The speed stays at its last reading while nothing arrives, so the time left fades out whole.
  const [rate, setRate] = useState({ speed: 0, stalled: false, turn: 0 })
  useEffect(() => {
    const start = performance.now()
    let received = 0
    let arrived = start
    // The last three seconds' readings, which the speed is averaged over.
    let samples = [{ at: start, received }]
    // Bytes are counted as each download tells of them, since the row's own sum falls when one
    // finishes, and a finished one is gone from the store with its last bytes.
    const unsubscribe = useKoharuStore.subscribe(({ downloads }, previous) => {
      if (downloads === previous.downloads) return
      let gained = 0
      for (const download of Object.values(downloads)) {
        // A file that starts over is at fewer bytes than before, which isn't an arrival.
        const was = previous.downloads[String(download.id)]?.completed ?? 0
        gained += Math.max(0, download.completed - was)
      }
      for (const [id, was] of Object.entries(previous.downloads)) {
        if (!(id in downloads) && was.state === 'running')
          gained += Math.max(0, was.total - was.completed)
      }
      if (gained > 0) {
        received += gained
        arrived = performance.now()
      }
    })
    const timer = setInterval(() => {
      const now = performance.now()
      samples = [...samples.slice(-3), { at: now, received }]
      const speed = ((received - samples[0].received) * 1000) / (now - samples[0].at)
      setRate((rate) => ({
        speed: speed > 0 ? speed : rate.speed,
        stalled: now - arrived >= STALLED,
        turn: Math.floor((now - start) / TURN) % 2,
      }))
    }, 1000)
    return () => {
      unsubscribe()
      clearInterval(timer)
    }
  }, [])

  const left = total > completed && rate.speed > 0 ? (total - completed) / rate.speed : null
  const shown = rate.stalled ? null : left !== null && rate.turn === 1 ? 'left' : 'amount'
  const locale = i18n.language
  const amount = bytes(completed, locale)
  // Hours and minutes, minutes, or under a minute and a half seconds, as the language writes them.
  const minutes = Math.round((left ?? 0) / 60)
  const time =
    left === null
      ? null
      : new Intl.DurationFormat(locale, { style: 'short' }).format(
          minutes >= 60
            ? { hours: Math.floor(minutes / 60), minutes: minutes % 60 }
            : left >= 90
              ? { minutes }
              : { seconds: Math.max(1, Math.round(left)) },
        )
  // One side fades out before the other fades in.
  const side = (visible: boolean) =>
    cn(
      'col-start-1 row-start-1 truncate transition-opacity duration-400 motion-reduce:transition-none',
      visible ? 'opacity-100 delay-400' : 'opacity-0',
    )
  return (
    <div className='mt-1.5 flex gap-2 text-[10px] text-muted-foreground tabular-nums'>
      <div className='grid min-w-0'>
        <span aria-hidden={shown !== 'amount'} className={side(shown === 'amount')}>
          {total > 0
            ? t('activity.downloaded', { completed: amount, total: bytes(total, locale) })
            : amount}
        </span>
        <span aria-hidden={shown !== 'left'} className={side(shown === 'left')}>
          {time !== null && t('activity.timeLeft', { time })}
        </span>
      </div>
      <span className='ml-auto shrink-0'>
        {rate.stalled
          ? t('activity.waitingForConnection')
          : rate.speed > 0 && bytes(rate.speed, locale, '-per-second')}
      </span>
    </div>
  )
}

/** Bytes as `locale` writes them, in the largest decimal unit they fill. */
function bytes(count: number, locale: string, per = ''): string {
  const [unit, scale] =
    count >= 1e9 ? ['gigabyte', 1e9] : count >= 1e6 ? ['megabyte', 1e6] : ['kilobyte', 1e3]
  const digits = scale === 1e3 ? 0 : 1
  return new Intl.NumberFormat(locale, {
    style: 'unit',
    unit: unit + per,
    unitDisplay: 'short',
    minimumFractionDigits: digits,
    maximumFractionDigits: digits,
  }).format(count / scale)
}

function JobItem({ job }: { job: Job }) {
  const { t } = useTranslation()
  const dismiss = useKoharuStore((state) => state.dismissJob)
  // The pipeline reports which page it is on; the rail has already loaded the
  // labels, so this resolves from cache rather than fetching.
  const pages = usePages(job.page !== null).data
  // Numbered by position in the rail, so the row says where in the run this
  // is as well as which file: a scan filename alone rarely tells you.
  const pageIndex = job.page ? (pages?.findIndex((page) => page.id === job.page) ?? -1) : -1
  const page = pageIndex >= 0 ? pages?.[pageIndex] : undefined
  const pageLabel = page
    ? t('activity.pageLabel', { number: pageIndex + 1, label: page.label })
    : undefined
  if (job.state === 'failed') {
    return (
      <Failure
        message={job.error || t('activity.processingFailed')}
        onDismiss={() => dismiss(job.id)}
      />
    )
  }
  const percent = progress(job.completed, job.total)
  return (
    <div className='border-b p-3 last:border-b-0'>
      <div className='grid grid-cols-[1rem_minmax(0,1fr)_2.25rem_1.5rem] items-start gap-x-2.5'>
        <span className='mt-1.5 size-1.5 justify-self-center rounded-full bg-primary' />
        <div className='min-w-0'>
          <span className='block truncate text-[12px] font-medium capitalize'>
            {job.stage
              ? t(`phase.${job.stage}`, { defaultValue: job.stage })
              : t('activity.processing')}
          </span>
        </div>
        <span className='pt-0.5 text-right text-[10px] tabular-nums'>
          {percent !== null ? `${percent}%` : null}
        </span>
        <Button
          size='icon-xs'
          variant='ghost'
          className='-mt-1'
          aria-label={t('activity.stop')}
          onClick={() => void call(commands.stopJob, job.id).catch(() => undefined)}
        >
          <Square className='size-2.5 fill-current' />
        </Button>
        {pageLabel ? (
          <p className='col-start-2 col-end-4 mt-0.5 truncate text-[10px] text-muted-foreground'>
            {pageLabel}
          </p>
        ) : null}
        {job.model ? (
          <p className='col-start-2 col-end-4 truncate text-[10px] text-muted-foreground'>
            {job.model}
          </p>
        ) : null}
        <div className='col-start-2 col-end-4'>
          <Progress value={percent} />
        </div>
      </div>
    </div>
  )
}

function Failure({ message, onDismiss }: { message: string; onDismiss: () => void }) {
  const { t } = useTranslation()
  return (
    <div className='grid grid-cols-[1rem_minmax(0,1fr)_2.25rem_1.5rem] items-start gap-x-2.5 border-b p-3 text-[11px] last:border-b-0'>
      <CircleAlert className='mt-0.5 size-3.5 justify-self-center text-destructive' />
      <span className='col-start-2 col-end-4 min-w-0 text-destructive'>{message}</span>
      <Button
        size='icon-xs'
        variant='ghost'
        className='-mt-1'
        aria-label={t('activity.dismiss')}
        onClick={onDismiss}
      >
        <X />
      </Button>
    </div>
  )
}

function Progress({ value }: { value: number | null }) {
  return (
    <div
      role='progressbar'
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={value ?? undefined}
      className='mt-2 h-1 overflow-hidden rounded-full bg-muted'
    >
      <div
        className={`h-full rounded-full bg-primary ${value === null ? 'w-1/2' : ''}`}
        style={value === null ? undefined : { width: `${value}%` }}
      />
    </div>
  )
}

function progress(completed: number, total: number): number | null {
  return total > 0 ? Math.min(100, Math.round((completed / total) * 100)) : null
}
