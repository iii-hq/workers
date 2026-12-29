// From T3 Code (MIT), see ade/NOTICE.
import { useDiffPrefs } from '@iii-workers/editor-prefs'
import type {
  CodeViewItem,
  DiffLineAnnotation,
  FileDiffLoadedFiles,
  FileDiffMetadata,
  SelectedLineRange,
} from '@pierre/diffs'
import {
  CodeView,
  type CodeViewHandle,
  type CodeViewReactOptions,
} from '@pierre/diffs/react'
import {
  type Ref,
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { Button } from '@/components/shadcn/button'
import { useContainerNarrow } from '@/hooks/use-container-narrow'
import { useTheme } from '@/hooks/use-theme'
import { FILE_DIFF_THEME } from '@/lib/file-diff-theme'
import { type CodeItem, useCode } from './code-context'
import css from './diff-view.css?inline'
import { FileMeta, FoldButton } from './FileHead'
import { isLong } from './folds'
import { LineNotes } from './LineNotes'
import type { Notes } from './threads'
import { useLineChoice } from './use-line-choice'
import { useCodeViewScrollRestore } from './use-scroll-restore'

/** As in FileDiff.tsx: two halves need about 40 characters each. */
const SPLIT_MIN_WIDTH = 640
/**
 * Marking words and colouring code take as long as a line squared, and the
 * viewer has one limit for all files (`file-diff-parse.ts` has the numbers).
 */
const MAX_LINE = 300
/** Lines of a file above which it stays without colours. */
const MAX_COLOURED = 10_000

export interface DiffViewHandle {
  goTo: (path: string) => void
  /** Its files are folded or unfolded as a whole: no earlier line counts. */
  forgetPlace: () => void
  choose: (path: string) => void
}

const asOurs = (item: CodeViewItem<Notes>) => item as CodeItem

// Outside of the component: the viewer draws every head and note again when
// one of these is another function. What changes comes through the context.
const renderHeaderPrefix = (item: CodeViewItem<Notes>) => (
  <FoldButton item={asOurs(item)} />
)
const renderHeaderMetadata = (item: CodeViewItem<Notes>) => (
  <FileMeta item={asOurs(item)} />
)
const renderAnnotation = (
  { metadata }: { metadata: Notes },
  item: CodeViewItem<Notes>,
) => <LineNotes notes={metadata} item={asOurs(item)} />
const renderFooter = () => <NextPart />

/**
 * The library's controls that open the lines around a change say that they are
 * buttons, but no key reaches them. The copies beside the gutter stay as is.
 */
function reachExpanders(container: HTMLElement) {
  for (const control of container.shadowRoot?.querySelectorAll<HTMLElement>(
    '[data-gutter] [data-expand-button]:not([tabindex])',
  ) ?? []) {
    control.tabIndex = 0
    control.setAttribute(
      'aria-label',
      control.hasAttribute('data-expand-up')
        ? 'Show unchanged lines above'
        : control.hasAttribute('data-expand-down')
          ? 'Show unchanged lines below'
          : 'Show unchanged lines',
    )
    control.addEventListener('keydown', (event) => {
      if (event.key !== 'Enter' && event.key !== ' ') return
      event.preventDefault()
      control.click()
    })
  }
}

export function DiffView({
  ref,
  place,
  items,
  wrap,
  canComment,
  onComment,
  onInView,
  loadLines,
}: {
  ref: Ref<DiffViewHandle>
  /** What is shown, whatever its files: it comes back at the line it was left. */
  place: string
  items: CodeItem[]
  wrap: boolean
  /** Lines can be chosen now. */
  canComment: boolean
  onComment: (path: string, range: SelectedLineRange) => void
  onInView: (path: string) => void
  /** Both sides whole, to open the lines around a change; `null` where
   * they can't be read. */
  loadLines: ((diff: FileDiffMetadata) => Promise<FileDiffLoadedFiles>) | null
}) {
  const [theme] = useTheme()
  const [prefs] = useDiffPrefs()
  const [widthRef, narrow] = useContainerNarrow(SPLIT_MIN_WIDTH)
  const viewer = useRef<CodeViewHandle<Notes>>(null)
  const { next } = useCode()
  const restore = useCodeViewScrollRestore(
    place,
    !next.more,
    next.more && !next.loading && next.failed === null ? next.load : null,
    ({ id, lineNumber, side }) => {
      const item = items.find((one) => one.id === id)
      const last = item?.fileDiff.hunks.at(-1)
      if (!item || item.collapsed || !last) return false
      // Lines opened below the last change aren't open any more.
      return side === 'additions'
        ? lineNumber < last.additionStart + last.additionCount
        : lineNumber < last.deletionStart + last.deletionCount
    },
  )
  const attach = useCallback(
    (handle: CodeViewHandle<Notes> | null) => {
      viewer.current = handle
      restore.attach(handle)
    },
    [restore],
  )
  const scroller = useRef<HTMLDivElement>(null)
  const [dragged, setDragged] = useState<{
    id: string
    range: SelectedLineRange
  } | null>(null)
  const { choice, begin, end, onKeyDown } = useLineChoice({
    onMove: ({ id, range }) =>
      viewer.current?.scrollTo({ type: 'range', id, range, align: 'nearest' }),
    onDone: ({ id, range }) => onComment(id, range),
  })

  // The viewer draws everything again when an option is another one, so its
  // callbacks stay the same and look up the newest here.
  const latest = useRef({ onComment, loadLines })
  useLayoutEffect(() => {
    latest.current = { onComment, loadLines }
  })
  // One opened file with thousands of changes would stand still for seconds.
  const marksWords = !items.some((item) => !item.collapsed && isLong(item.file))
  const canLoad = loadLines !== null
  const split = prefs.diffLayout === 'split' && !narrow
  const options = useMemo<CodeViewReactOptions<Notes>>(
    () => ({
      diffStyle: split ? 'split' : 'unified',
      overflow: wrap ? 'wrap' : 'scroll',
      lineDiffType: marksWords ? 'word-alt' : 'none',
      maxLineDiffLength: MAX_LINE,
      tokenizeMaxLineLength: MAX_LINE,
      tokenizeMaxLength: MAX_COLOURED,
      theme: FILE_DIFF_THEME,
      themeType: theme,
      stickyHeaders: true,
      unsafeCSS: css,
      // The heights in the style sheet; the viewer places its rows by them.
      itemMetrics: {
        diffHeaderHeight: 32,
        hunkSeparatorHeight: 24,
        spacing: 0,
        paddingTop: 0,
        paddingBottom: 8,
      },
      layout: { paddingTop: 0, paddingBottom: 0, gap: 0 },
      loadDiffFiles: canLoad
        ? (diff) =>
            latest.current.loadLines?.(diff) ??
            Promise.reject(new Error('Another commit is shown now'))
        : undefined,
      enableGutterUtility: canComment,
      enableLineSelection: canComment,
      // The plus drags only when somebody listens; the end of the selection
      // comes with it.
      onGutterUtilityClick: () => {},
      onLineSelectionEnd: (
        range: SelectedLineRange | null,
        context: { item: CodeViewItem<Notes> },
      ) => {
        setDragged(null)
        if (range) latest.current.onComment(context.item.id, range)
      },
      onPostRender: (container: HTMLElement) => {
        restore.flushAfterRender()
        reachExpanders(container)
      },
    }),
    [split, wrap, marksWords, theme, canComment, canLoad, restore],
  )

  useImperativeHandle(ref, () => ({
    goTo: (id) => {
      restore.discard()
      viewer.current?.scrollTo({ type: 'item', id, align: 'start' })
    },
    forgetPlace: restore.discard,
    choose: (id) => {
      const item = items.find((one) => one.id === id)
      if (!item) return
      begin(item)
      scroller.current?.focus({ preventScroll: true })
    },
  }))

  const keepScroller = useCallback((node: HTMLDivElement | null) => {
    scroller.current = node
    // The item's header folds as this one scrolls (`use-folding-header.ts`).
    node?.setAttribute('data-item-scroll', '')
  }, [])

  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: the keys are for the lines inside
    <div
      ref={widthRef}
      className="relative min-h-0 min-w-0 flex-1"
      onKeyDown={(event) => {
        if (event.target === scroller.current) onKeyDown(event)
      }}
      onPointerDown={end}
    >
      <CodeView<Notes>
        ref={attach}
        containerRef={keepScroller}
        className="@container h-full overflow-auto outline-none [--diffs-font-family:var(--font-code)] [scrollbar-gutter:stable]"
        items={items}
        options={options}
        selectedLines={choice ?? dragged}
        onSelectedLinesChange={setDragged}
        onScroll={(top, view) => {
          restore.onScroll(top, view)
          // The last file that begins above the first line in sight.
          const there = view
            .getRenderedItems()
            .filter(({ id }) => (view.getTopForItem(id) ?? 0) <= top + 1)
            .at(-1)
          if (there) onInView(there.id)
        }}
        renderHeaderPrefix={renderHeaderPrefix}
        renderHeaderMetadata={renderHeaderMetadata}
        renderAnnotation={
          renderAnnotation as (
            annotation: DiffLineAnnotation<Notes> | { metadata: Notes },
            item: CodeViewItem<Notes>,
          ) => React.ReactNode
        }
        renderCodeViewFooter={renderFooter}
      />
      <p role="status" className="sr-only">
        {choice
          ? `${choice.words}. Arrows move, Shift takes more lines, Enter writes a comment, Escape ends it.`
          : ''}
      </p>
    </div>
  )
}

/** The end of what is there: the next part comes when it is nearly in sight. */
function NextPart() {
  const { next } = useCode()
  const { more, loading, failed, load, loaded } = next
  const place = useRef<HTMLDivElement>(null)
  const latest = useRef(load)
  useLayoutEffect(() => {
    latest.current = load
  })
  // After an error it waits for the person, or it would ask for ever.
  const waits = more && !loading && failed === null
  // biome-ignore lint/correctness/useExhaustiveDependencies: after each part, look again whether the end is still in sight
  useEffect(() => {
    if (!waits || !place.current) return
    const observer = new IntersectionObserver(
      ([entry]) => {
        if (entry.isIntersecting) latest.current()
      },
      { rootMargin: '600px' },
    )
    observer.observe(place.current)
    return () => observer.disconnect()
  }, [waits, loaded])
  if (!more) return null
  return (
    <div
      ref={place}
      className="flex min-h-10 flex-wrap items-center justify-center gap-2 px-3 py-2 text-xs text-ink-faint"
    >
      {failed !== null ? (
        <>
          <span role="alert">The rest could not be read: {failed}</span>
          <Button size="xs" variant="secondary" onClick={load}>
            Try again
          </Button>
        </>
      ) : (
        <span role="status">{loading ? 'Reading more files…' : ''}</span>
      )}
    </div>
  )
}
