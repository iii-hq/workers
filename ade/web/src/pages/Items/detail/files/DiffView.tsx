// From T3 Code (MIT), see ade/NOTICE.
import { useDiffPrefs } from '@iii-workers/editor-prefs'
import type {
  CodeViewItem,
  DiffLineAnnotation,
  FileDiffLoadedFiles,
  FileDiffMetadata,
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
  items,
  wrap,
  onInView,
  loadLines,
}: {
  ref: Ref<DiffViewHandle>
  items: CodeItem[]
  wrap: boolean
  onInView: (path: string) => void
  /** Both sides whole, to open the lines around a change; `null` where
   * they can't be read. */
  loadLines: ((diff: FileDiffMetadata) => Promise<FileDiffLoadedFiles>) | null
}) {
  const [theme] = useTheme()
  const [prefs] = useDiffPrefs()
  const [widthRef, narrow] = useContainerNarrow(SPLIT_MIN_WIDTH)
  const viewer = useRef<CodeViewHandle<Notes>>(null)
  // The viewer draws everything again when an option is another one, so its
  // callback stays the same and looks up the newest here.
  const latest = useRef(loadLines)
  useLayoutEffect(() => {
    latest.current = loadLines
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
            latest.current?.(diff) ??
            Promise.reject(new Error('Another commit is shown now'))
        : undefined,
      onPostRender: (container: HTMLElement) => reachExpanders(container),
    }),
    [split, wrap, marksWords, theme, canLoad],
  )

  useImperativeHandle(ref, () => ({
    goTo: (id) =>
      viewer.current?.scrollTo({ type: 'item', id, align: 'start' }),
  }))

  // The item's header folds as this one scrolls (`use-folding-header.ts`).
  const markScroller = useCallback((node: HTMLDivElement | null) => {
    node?.setAttribute('data-item-scroll', '')
  }, [])

  return (
    <div ref={widthRef} className="relative min-h-0 min-w-0 flex-1">
      <CodeView<Notes>
        ref={viewer}
        containerRef={markScroller}
        className="@container h-full overflow-auto outline-none [--diffs-font-family:var(--font-code)] [scrollbar-gutter:stable]"
        items={items}
        options={options}
        onScroll={(top, view) => {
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
