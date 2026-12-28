'use client'

import { useQuery } from '@tanstack/react-query'
import { observeElementRect, useVirtualizer } from '@tanstack/react-virtual'
import { FilePlus2, FolderOpen, LoaderCircle, MoreHorizontal, Search, Settings } from 'lucide-react'
import {
  useEffect,
  useMemo,
  useRef,
  useState,
  // Fork: the page list's arrow keys.
  type KeyboardEvent as ReactKeyboardEvent,
  // Fork: the page drag.
  type PointerEvent as ReactPointerEvent,
} from 'react'
import { useTranslation } from 'react-i18next'

// Fork: dragging pages safely, ours (components/chapter).
import { FIELDS } from '@/components/chapter/api'
import { DropLine } from '@/components/chapter/LayerDrag'
import { usePageDrag } from '@/components/chapter/PageDrag'
import { useSendState } from '@/components/chapter/send'
import { ResourceMonitor } from '@/components/editor/ResourceMonitor'
import { call } from '@/lib/backend'
import {
  pageKey,
  pagesKey,
  preparedPageKey,
  projectKey,
  queryClient,
  refresh,
  useImportPages,
  usePage,
  usePages,
} from '@/lib/queries'
import { pipelineStages, shortcutKey, useKoharuStore } from '@/lib/store'
import { prefetchCanvasPages, showCanvasPage } from '@koharu/bridge/canvas'
import {
  commands,
  type CanvasPagePreparation,
  type Page,
  type PageImportSource,
  type PageSummary,
  type ProjectInfo,
  type Stage,
} from '@koharu/bridge/protocol'
// Fork: the page's menu on a right-click, and the confirm before Delete (after upstream's
// 2c533c6).
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@koharu/ui/components/alert-dialog'
import { Button } from '@koharu/ui/components/button'
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from '@koharu/ui/components/context-menu'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@koharu/ui/components/dialog'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@koharu/ui/components/dropdown-menu'
import { Input } from '@koharu/ui/components/input'
import { ScrollArea } from '@koharu/ui/components/scroll-area'
import { Tooltip, TooltipContent, TooltipTrigger } from '@koharu/ui/components/tooltip'
import { cn } from '@koharu/ui/lib/utils'

const emptyPages: PageSummary[] = []

interface IntentPrefetchState {
  project: string
  revision: number
  pages: Set<string>
}

export function PageRail() {
  const { t } = useTranslation()
  const pages = usePages().data ?? emptyPages
  const active = usePage().data?.id ?? null
  const selected = useKoharuStore((state) => state.selectedPages)
  const selectPages = useKoharuStore((state) => state.selectPages)
  const selectLayers = useKoharuStore((state) => state.selectLayers)
  const setSettingsOpen = useKoharuStore((state) => state.setSettingsOpen)
  const { importPages, importing } = useImportPages()
  const anchor = useRef<number | null>(null)
  const selectionRequest = useRef(0)
  // Fork: the page `select` last asked the window for, until the window shows it.
  const requestedPage = useRef<string | null>(null)
  const intentPrefetch = useRef<IntentPrefetchState | null>(null)
  // Fork: the page the last single press landed on. A double-click renames a page only when its
  // first click was on that page too: a menu that closes on an outside click takes that click,
  // and the next click on a page would otherwise read as a double-click.
  const firstPress = useRef<string | null>(null)
  useEffect(() => {
    const press = (event: MouseEvent) => {
      if (event.detail !== 1) return
      const page = event.target instanceof Element ? event.target.closest('[data-page]') : null
      firstPress.current = page?.getAttribute('data-page') ?? null
    }
    window.addEventListener('mousedown', press, true)
    return () => window.removeEventListener('mousedown', press, true)
  }, [])
  const [query, setQuery] = useState('')
  const [renaming, setRenaming] = useState<PageSummary | null>(null)
  const [renameValue, setRenameValue] = useState('')
  // Fork: the page Delete asks about, kept while its dialog closes so the dialog still names it
  //.
  const [deleting, setDeleting] = useState<{
    page: PageSummary
    place: number
  } | null>(null)
  const [confirmingDelete, setConfirmingDelete] = useState(false)
  const normalized = query.trim().toLocaleLowerCase()
  const visiblePages = useMemo(
    () =>
      pages
        .map((page, index) => ({ page, index }))
        .filter(({ page }) => !normalized || page.label.toLocaleLowerCase().includes(normalized)),
    [normalized, pages],
  )
  const pageList = useRef<HTMLDivElement>(null)
  // Fork: the list's content, which the page drag measures its drop place from.
  const pageContent = useRef<HTMLDivElement>(null)
  const pageVirtualizer = useVirtualizer({
    count: visiblePages.length,
    getScrollElement: () => pageList.current,
    getItemKey: (index) => visiblePages[index]?.page.id ?? index,
    estimateSize: () => 72,
    gap: 2,
    overscan: 6,
    initialRect: { width: 240, height: 600 },
    observeElementRect: (instance, callback) =>
      observeElementRect(instance, (rect) =>
        callback({ width: rect.width || 240, height: rect.height || 600 }),
      ),
  })

  useEffect(
    () => () => {
      selectionRequest.current += 1
    },
    [],
  )

  // Fork: dragging a page safely. No drag while the list is filtered, since a drop would jump
  // the hidden pages, nor while a Run or a Send reads the page order.
  const running = useKoharuStore((state) =>
    Object.values(state.jobs).some((job) => job.state === 'running'),
  )
  const sending = useSendState((state) => state.started !== null)
  const pageDrag = usePageDrag({
    content: pageContent,
    viewport: pageList,
    rows: () => pageVirtualizer.measurementsCache,
    blocked: Boolean(normalized) || running || sending,
    onMove: (page, target) =>
      void call(commands.movePage, page, target)
        .then(() => refresh(projectKey, pagesKey, pageKey))
        .catch(() => undefined),
  })

  const select = (index: number, additive: boolean, range: boolean) => {
    const page = pages[index]
    if (!page) return
    let next: string[]
    if (range && anchor.current !== null) {
      const start = Math.min(anchor.current, index)
      const end = Math.max(anchor.current, index)
      const rangeIds = pages.slice(start, end + 1).map((item) => item.id)
      next = additive ? [...new Set([...selected, ...rangeIds])] : rangeIds
    } else if (additive) {
      next = selected.includes(page.id)
        ? selected.filter((id) => id !== page.id)
        : [...selected, page.id]
      anchor.current = index
    } else {
      next = [page.id]
      anchor.current = index
    }
    const previousProject = queryClient.getQueryData<ProjectInfo | null>(projectKey)
    const previousPage = queryClient.getQueryData<Page | null>(pageKey)
    const prepared = queryClient.getQueryData<CanvasPagePreparation>(preparedPageKey(page.id))
    const activated = showCanvasPage(page.id, previousProject?.revision ?? null)
    const request = ++selectionRequest.current
    requestedPage.current = page.id
    const synchronize = () => {
      if (selectionRequest.current !== request) return
      if (activated && previousProject && prepared?.revision === previousProject.revision) {
        queryClient.setQueryData(projectKey, {
          ...previousProject,
          active_page: page.id,
        })
        queryClient.setQueryData(pageKey, prepared.page)
      }
      selectPages(next)
      selectLayers([])
      void call(commands.selectPage, page.id)
        .then((selection) => {
          if (selectionRequest.current !== request) return
          queryClient.setQueryData(projectKey, selection.project)
          queryClient.setQueryData(pageKey, selection.page)
        })
        .catch(() => {
          if (selectionRequest.current !== request) return
          requestedPage.current = null
          if (queryClient.getQueryData<ProjectInfo | null>(projectKey)?.active_page === page.id) {
            queryClient.setQueryData(projectKey, previousProject)
            queryClient.setQueryData(pageKey, previousPage)
          }
        })
    }
    if (activated) {
      requestAnimationFrame(() => window.setTimeout(synchronize, 0))
    } else {
      synchronize()
    }
  }

  // Fork: ↑/↓ turn the page while the list has the focus, as clicking one gives it. Taking
  // the keys here keeps them from the fork's block stepping, which yields to them.
  const turnPage = (event: ReactKeyboardEvent) => {
    if (event.key !== 'ArrowUp' && event.key !== 'ArrowDown') return
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return
    if (event.target !== pageList.current) return
    event.preventDefault()
    turn(event.key === 'ArrowDown' ? 1 : -1)
  }

  // Fork: one page on or back in the order the list shows, from ↑/↓ here and from the
  // Previous page and Next page shortcuts anywhere outside a field or dialog. It steps from the
  // page last asked for, so a held or quickly repeated key doesn't ask for the same page again
  // before the window has answered.
  const turn = (delta: 1 | -1) => {
    const from = requestedPage.current ?? active
    const current = visiblePages.findIndex(({ page }) => page.id === from)
    const next =
      current < 0
        ? delta > 0
          ? 0
          : visiblePages.length - 1
        : Math.min(Math.max(current + delta, 0), visiblePages.length - 1)
    const item = visiblePages[next]
    if (!item || next === current) return
    select(item.index, false, false)
    pageVirtualizer.scrollToIndex(next)
  }
  const latestTurn = useRef(turn)
  latestTurn.current = turn
  // The page asked for is shown once the window answers, and a page shown some other way
  // (an undo, an agent) is where the next turn starts.
  useEffect(() => {
    if (requestedPage.current === active) requestedPage.current = null
  }, [active])

  useEffect(() => {
    const down = (event: KeyboardEvent) => {
      if (event.altKey || event.ctrlKey || event.metaKey || event.defaultPrevented) return
      // A field, a control that takes PageUp/PageDown/Home/End itself, or a dialog over the page.
      const target = event.target
      if (
        target instanceof HTMLElement &&
        target.closest(`${FIELDS}, [role="dialog"], [role="alertdialog"]`)
      )
        return
      const { shortcuts } = useKoharuStore.getState()
      const key = shortcutKey(event)
      const delta = key === shortcuts.next_page ? 1 : key === shortcuts.previous_page ? -1 : 0
      if (!delta) return
      event.preventDefault()
      latestTurn.current(delta)
    }
    window.addEventListener('keydown', down)
    return () => window.removeEventListener('keydown', down)
  }, [])

  const prefetchOnIntent = (page: string) => {
    const project = queryClient.getQueryData<ProjectInfo | null>(projectKey)
    if (!project || project.active_page === page) return
    let state = intentPrefetch.current
    if (!state || state.project !== project.name || state.revision !== project.revision) {
      state = {
        project: project.name,
        revision: project.revision,
        pages: new Set(),
      }
      intentPrefetch.current = state
    }
    const prepared = queryClient.getQueryData<CanvasPagePreparation>(preparedPageKey(page))
    if (prepared?.revision === project.revision || state.pages.has(page)) return
    state.pages.add(page)
    void prefetchCanvasPages([page])
      .then((pages) => {
        const current = queryClient.getQueryData<ProjectInfo | null>(projectKey)
        const preparedPage = pages.find(
          (candidate) => candidate.page.id === page && candidate.revision === project.revision,
        )
        if (
          preparedPage &&
          current?.name === project.name &&
          current.revision === preparedPage.revision
        ) {
          queryClient.setQueryData(preparedPageKey(page), preparedPage)
          return
        }
        if (intentPrefetch.current === state) state.pages.delete(page)
      })
      .catch(() => {
        if (intentPrefetch.current === state) state.pages.delete(page)
      })
  }

  const deletePage = (page: string) =>
    void call(commands.deletePages, [page])
      .then(() => {
        selectPages(selected.filter((selectedPage) => selectedPage !== page))
        if (active === page) selectLayers([])
        return refresh(projectKey, pagesKey, pageKey)
      })
      .catch(() => undefined)

  // Fork: one stage on one page, apart from the run control's scope, which stays as it was.
  const runOnPage = (page: string, stage: Stage) =>
    void call(
      commands.process,
      { scope: 'pages', value: [page] },
      { operation: 'only', stage },
    ).catch(() => undefined)

  const openRename = (page: PageSummary) => {
    setRenaming(page)
    setRenameValue(page.label)
  }

  const closeRename = () => {
    setRenaming(null)
    setRenameValue('')
  }

  const submitRename = () => {
    const page = renaming
    const label = renameValue.trim()
    if (!page || !label || label === page.label) {
      closeRename()
      return
    }
    void call(commands.renamePage, page.id, label)
      .then(() => refresh(projectKey, pagesKey, pageKey))
      .catch(() => undefined)
      .finally(closeRename)
  }

  return (
    <>
      {/* Fork: the page list's arrow keys. */}
      <aside
        className='flex h-full min-h-0 flex-col bg-[var(--surface-sidebar)]'
        onKeyDown={turnPage}
      >
        <header className='flex h-10 shrink-0 items-center px-2.5'>
          <div className='flex min-w-0 items-center gap-2'>
            <h2 className='text-[11px] font-semibold'>{t('navigator.pages')}</h2>
            <span className='rounded-full bg-primary/[0.07] px-1.5 py-0.5 text-[9px] text-muted-foreground tabular-nums'>
              {pages.length}
            </span>
          </div>
          {/* One selected page behaves exactly like acting on the active
              page, so saying so would be noise. */}
          {selected.length > 1 && (
            <span
              role='status'
              aria-live='polite'
              className='ml-auto text-[9px] text-muted-foreground tabular-nums'
            >
              {t('navigator.selected', { count: selected.length })}
            </span>
          )}
        </header>

        {pages.length > 0 && (
          <div className='border-b px-2 py-1.5'>
            <label className='flex h-6 items-center gap-1.5 rounded-md border border-input bg-background/70 px-1.5'>
              <Search className='size-3 text-muted-foreground' />
              <Input
                value={query}
                aria-label={t('navigator.filter')}
                placeholder={t('navigator.filter')}
                className='h-5 min-w-0 border-0 bg-transparent p-0 text-[11px] shadow-none focus-visible:ring-0 md:text-[11px]'
                onChange={(event) => setQuery(event.currentTarget.value)}
              />
            </label>
          </div>
        )}

        {pages.length === 0 ? (
          <div className='flex min-h-0 flex-1 flex-col items-center justify-center px-4 text-center'>
            <p className='text-[11px] font-medium'>{t('navigator.emptyTitle')}</p>
            <p className='mt-1 text-[10px] leading-4 text-muted-foreground'>
              {t('navigator.emptyDescription')}
            </p>
            <div className='mt-3'>
              <PageImportMenu importing={importing} onImport={importPages} />
            </div>
          </div>
        ) : visiblePages.length === 0 ? (
          <div className='grid flex-1 place-items-center px-4 text-center text-[10px] text-muted-foreground'>
            {t('navigator.noResults')}
          </div>
        ) : (
          <ScrollArea
            className='min-h-0 flex-1'
            viewportClassName='px-1.5 py-1.5'
            viewportRef={pageList}
          >
            <div
              ref={pageContent}
              className='relative w-full'
              style={{ height: pageVirtualizer.getTotalSize() }}
            >
              {pageVirtualizer.getVirtualItems().map((virtualRow) => {
                const item = visiblePages[virtualRow.index]
                if (!item) return null
                const { page, index } = item
                return (
                  <div
                    key={virtualRow.key}
                    data-index={virtualRow.index}
                    className='absolute top-0 left-0 w-full'
                    style={{ transform: `translateY(${virtualRow.start}px)` }}
                  >
                    <PageItem
                      page={page}
                      place={index + 1}
                      active={active === page.id}
                      selected={selected.includes(page.id)}
                      dragged={pageDrag.dragging === page.id}
                      onIntent={active === page.id ? undefined : () => prefetchOnIntent(page.id)}
                      onSelect={(additive, range) => select(index, additive, range)}
                      onPointerDown={(event) => pageDrag.start(event, page.id, index)}
                      running={running}
                      onRun={(stage) => runOnPage(page.id, stage)}
                      onRename={() => openRename(page)}
                      onDoubleClick={() => {
                        if (firstPress.current === page.id) openRename(page)
                      }}
                      onDelete={() => {
                        setDeleting({ page, place: index + 1 })
                        setConfirmingDelete(true)
                      }}
                    />
                  </div>
                )
              })}
              <DropLine top={pageDrag.line} />
            </div>
          </ScrollArea>
        )}

        <div className='@container mt-auto flex shrink-0 items-center gap-2 px-2 py-2'>
          <Tooltip>
            <TooltipTrigger
              render={
                <Button
                  type='button'
                  variant='ghost'
                  size='icon'
                  className='size-8 text-muted-foreground hover:bg-foreground/[0.06] hover:text-foreground'
                  aria-label={t('menu.settings')}
                  onClick={() => setSettingsOpen(true)}
                />
              }
            >
              <Settings className='size-4' />
            </TooltipTrigger>
            <TooltipContent side='right'>{t('menu.settings')}</TooltipContent>
          </Tooltip>
          <ResourceMonitor />
        </div>
      </aside>

      <Dialog
        open={renaming !== null}
        onOpenChange={(open) => {
          if (!open) closeRename()
        }}
      >
        <DialogContent className='sm:max-w-md'>
          <form
            onSubmit={(event) => {
              event.preventDefault()
              submitRename()
            }}
          >
            <DialogHeader>
              <DialogTitle>{t('navigator.renameTitle')}</DialogTitle>
              <DialogDescription>{t('navigator.renameDescription')}</DialogDescription>
            </DialogHeader>
            <Input
              autoFocus
              value={renameValue}
              aria-label={t('navigator.pageName')}
              className='mt-4'
              onChange={(event) => setRenameValue(event.currentTarget.value)}
            />
            <DialogFooter className='mt-4'>
              <Button type='button' variant='ghost' onClick={closeRename}>
                {t('common.cancel')}
              </Button>
              <Button type='submit' disabled={!renameValue.trim()}>
                {t('navigator.rename')}
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>

      {/* Fork: a page holds its blocks with their tags, flags and Send's lines, so Delete asks
          first. */}
      <AlertDialog open={confirmingDelete} onOpenChange={setConfirmingDelete}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t('navigator.deleteTitle')}</AlertDialogTitle>
            <AlertDialogDescription>
              {t('navigator.deleteDescription', {
                place: deleting?.place,
                page: deleting?.page.label,
              })}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t('common.cancel')}</AlertDialogCancel>
            <AlertDialogAction
              variant='destructive'
              onClick={() => {
                setConfirmingDelete(false)
                if (deleting) deletePage(deleting.page.id)
              }}
            >
              {t('navigator.delete')}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  )
}

function PageImportMenu({
  importing,
  onImport,
}: {
  importing: boolean
  onImport: (source: PageImportSource) => void
}) {
  const { t } = useTranslation()
  const icon = importing ? (
    <LoaderCircle className='size-3.5 animate-spin' />
  ) : (
    <FilePlus2 className='size-3.5' />
  )

  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        render={
          <Button
            size='sm'
            variant='outline'
            disabled={importing}
            aria-busy={importing}
            className='rounded-lg text-[10px]'
          />
        }
      >
        {icon}
        {importing ? t('navigator.importingAction') : t('navigator.importAction')}
      </DropdownMenuTrigger>
      <DropdownMenuContent align='start' className={compactMenu}>
        <DropdownMenuItem
          disabled={importing}
          className={compactItem}
          onClick={() => onImport('files')}
        >
          <FilePlus2 />
          {t('navigator.importFiles')}
        </DropdownMenuItem>
        <DropdownMenuItem
          disabled={importing}
          className={compactItem}
          onClick={() => onImport('folder')}
        >
          <FolderOpen />
          {t('navigator.importFolder')}
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

// Fork: the browser's own drag replaced by the page drag, and each page's place shown,
// since a moved page keeps its name.
function PageItem({
  page,
  place,
  active,
  selected,
  dragged,
  onIntent,
  onSelect,
  onPointerDown,
  running,
  onRun,
  onRename,
  onDoubleClick,
  onDelete,
}: {
  page: PageSummary
  place: number
  active: boolean
  selected: boolean
  dragged: boolean
  onIntent?: () => void
  onSelect: (additive: boolean, range: boolean) => void
  onPointerDown: (event: ReactPointerEvent) => void
  running: boolean
  onRun: (stage: Stage) => void
  onRename: () => void
  onDoubleClick: () => void
  onDelete: () => void
}) {
  const { t } = useTranslation()

  return (
    // Fork: a right-click on the page opens the menu its ⋯ button does.
    <ContextMenu>
      <ContextMenuTrigger>
        <article
          data-page={page.id}
          data-active={active}
          data-selected={selected}
          className={cn(
            'group grid cursor-default grid-cols-[48px_minmax(0,1fr)] gap-2.5 rounded-xl p-1.5 transition-colors select-none',
            active
              ? 'bg-primary/[0.09] hover:bg-primary/[0.09]'
              : selected
                ? 'bg-foreground/[0.06] hover:bg-foreground/[0.08]'
                : 'hover:bg-foreground/[0.045]',
            dragged && 'opacity-50',
          )}
          onPointerEnter={onIntent}
          onFocus={onIntent}
          onClick={(event) => {
            if ((event.target as HTMLElement).closest('button,[role="menuitem"]')) return
            onSelect(event.ctrlKey || event.metaKey, event.shiftKey)
          }}
          onDoubleClick={onDoubleClick}
          onPointerDown={onPointerDown}
        >
          <div className='grid h-16 w-12 place-items-center overflow-hidden rounded-lg bg-[var(--surface-well)]'>
            {page.source_asset ? (
              <PageThumbnail page={page.id} asset={page.source_asset} label={page.label} />
            ) : (
              <span className='text-[9px] text-muted-foreground'>{t('navigator.noImage')}</span>
            )}
          </div>
          <div className='min-w-0 py-0.5'>
            <div className='flex items-start gap-1'>
              <span className='shrink-0 text-[10px] text-muted-foreground tabular-nums'>
                {place}
              </span>
              <span className='min-w-0 flex-1 truncate text-[10px] font-medium'>{page.label}</span>
              {/* Fork: not modal, so a click on another page while the menu is open reaches that
               * page. A modal menu takes that click to close, and the next one on the page reads
               * as a double-click, which renames it. */}
              <DropdownMenu modal={false}>
                <DropdownMenuTrigger
                  render={
                    <Button
                      variant='ghost'
                      size='icon-xs'
                      aria-label={t('navigator.actionsFor', {
                        page: page.label,
                      })}
                      className='-mt-1 shrink-0 opacity-0 shadow-none group-hover:opacity-100 aria-expanded:opacity-100'
                    />
                  }
                >
                  <MoreHorizontal />
                </DropdownMenuTrigger>
                <DropdownMenuContent align='end' className={compactMenu}>
                  <PageActions
                    Item={DropdownMenuItem}
                    Separator={DropdownMenuSeparator}
                    running={running}
                    onRun={onRun}
                    onRename={onRename}
                    onDelete={onDelete}
                  />
                </DropdownMenuContent>
              </DropdownMenu>
            </div>
            <p className='mt-1 text-[9px] leading-3.5 text-muted-foreground'>
              {t('navigator.layerCount', { count: page.layer_count })}
            </p>
            <p className='mt-1 text-[9px] text-muted-foreground tabular-nums'>
              {page.size.width} × {page.size.height}
            </p>
          </div>
        </article>
      </ContextMenuTrigger>
      <ContextMenuContent className={compactMenu}>
        <PageActions
          Item={ContextMenuItem}
          Separator={ContextMenuSeparator}
          running={running}
          onRun={onRun}
          onRename={onRename}
          onDelete={onDelete}
        />
      </ContextMenuContent>
    </ContextMenu>
  )
}

/** Fork: the page rail's small menus (Import, and a page's actions) are quick pickers beside a
 * button or thumbnail, so they are narrower and tighter than the shared menu defaults. */
const compactMenu = 'w-auto min-w-20 border border-border/50 p-0.5 shadow-sm ring-0'
const compactItem = 'min-h-7 gap-1 px-1.5 py-0.5 text-[11px] [&_svg:not([class*="size-"])]:size-3.5'

/** Fork: a page's actions, as the items of the menu `Item` and `Separator` belong to: each
 * pipeline stage on this page alone, in the pipeline's order, then Rename and Delete. The stages
 * wait while a run is going, as the run control's Run does. Text only, with short names, since
 * the menu opens from the page itself. */
function PageActions({
  Item,
  Separator,
  running,
  onRun,
  onRename,
  onDelete,
}: {
  Item: typeof DropdownMenuItem | typeof ContextMenuItem
  Separator: typeof DropdownMenuSeparator | typeof ContextMenuSeparator
  running: boolean
  onRun: (stage: Stage) => void
  onRename: () => void
  onDelete: () => void
}) {
  const { t } = useTranslation()
  return (
    <>
      {pipelineStages.map((stage) => (
        <Item key={stage} className={compactItem} disabled={running} onClick={() => onRun(stage)}>
          {t(`navigator.run.${stage}`)}
        </Item>
      ))}
      <Separator className='-mx-0.5 my-0.5' />
      <Item className={compactItem} onClick={onRename}>
        {t('navigator.rename')}
      </Item>
      <Item className={compactItem} variant='destructive' onClick={onDelete}>
        {t('navigator.delete')}
      </Item>
    </>
  )
}

function PageThumbnail({ page, asset, label }: { page: string; asset: string; label: string }) {
  const { t } = useTranslation()
  const [source, setSource] = useState<string | null>(null)
  const [settled, setSettled] = useState(false)

  useEffect(() => {
    setSettled(false)
    const timeout = window.setTimeout(() => setSettled(true), 100)
    return () => window.clearTimeout(timeout)
  }, [asset])

  const thumbnail = useQuery({
    queryKey: ['thumbnail', asset],
    queryFn: async () => new Uint8Array(await call(commands.getThumbnail, page)),
    enabled: settled,
    staleTime: Number.POSITIVE_INFINITY,
    notifyOnChangeProps: ['data'],
  }).data

  useEffect(() => {
    if (!thumbnail) return
    const url = URL.createObjectURL(new Blob([thumbnail.buffer], { type: 'image/webp' }))
    setSource(url)
    return () => {
      URL.revokeObjectURL(url)
    }
  }, [thumbnail])

  return (
    <div className='grid size-full place-items-center'>
      {source ? (
        // eslint-disable-next-line @next/next/no-img-element
        <img src={source} alt={label} draggable={false} className='size-full object-contain' />
      ) : (
        <span className='text-[9px] text-muted-foreground'>{t('common.loading')}</span>
      )}
    </div>
  )
}
