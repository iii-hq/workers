// From T3 Code (MIT), see ade/NOTICE.
// A service gives patches, and `ui/FileDiff` compares two whole files. So this
// uses the same library's `CodeView`, which draws only the lines near the view.
import { useDiffPrefs } from '@iii-workers/editor-prefs'
import type { FileDiffMetadata, SelectedLineRange } from '@pierre/diffs'
import { useMemo, useRef, useState } from 'react'
import { flushSync } from 'react-dom'
import { Button } from '@/components/shadcn/button'
import { Skeleton } from '@/components/shadcn/skeleton'
import { EmptyState } from '@/components/ui/EmptyState'
import { useContainerNarrow } from '@/hooks/use-container-narrow'
import { callWorker } from '../../api/calls'
import type {
  ChangedFile,
  FileAnswer,
  FilesAnswer,
  ItemAnswer,
  Problem,
} from '../../types'
import { findAction } from '../allowed-actions'
import { useItemActions } from '../item-actions'
import { wayToComment } from './actions'
import { CodeToolbar } from './CodeToolbar'
import { CodeUnavailable } from './CodeUnavailable'
import { CommitMenu, commitsOf } from './CommitMenu'
import { isCounted, isTestChangedFile } from './change-kinds'
import { type Code, CodeContext } from './code-context'
import { DiffView, type DiffViewHandle } from './DiffView'
import { FileTree } from './FileTree'
import { NO_FOLDS, withFold } from './folds'
import { LostThreads } from './LostThreads'
import { oldTextOf, onOf } from './lines'
import { ReviewBar } from './ReviewBar'
import {
  changeDrafts,
  NO_DRAFTS,
  type ReadDiff,
  useDrafts,
} from './review-drafts'
import { useCodeFiles } from './use-code-files'
import { useCodeItems } from './use-code-items'
import { useTicks } from './use-ticks'

/** Below this the tree would leave no room for the code. */
const TREE_MIN_WIDTH = 860

/** `null` while a later part has to say it. */
function knownTotal(pages: readonly FilesAnswer[], read: number) {
  const total = pages.at(-1)?.total ?? pages[0]?.total
  if (total != null) return Math.max(total, read)
  return pages.at(-1)?.next ? null : read
}

/** The code of a pull request: its files, their diffs, what is said on lines. */
export function FilesTab({
  worker,
  answer,
  visible,
}: {
  worker: string
  answer: ItemAnswer
  visible: boolean
}) {
  const { item } = answer
  const { moved, drafts } = useItemActions()
  const head = item.branch?.head_sha
  const [prefs, setPrefs] = useDiffPrefs()
  const [placeRef, narrow] = useContainerNarrow(TREE_MIN_WIDTH)
  const [treeOpen, setTreeOpen] = useState(true)
  const [folds, setFolds] = useState(NO_FOLDS)
  const [wrap, setWrap] = useState(true)
  const [whitespace, setWhitespace] = useState<boolean | null>(null)
  const [inView, setInView] = useState<string | null>(null)
  const [notice, setNotice] = useState<string | null>(null)
  const view = useRef<DiffViewHandle>(null)
  const [chosen, setChosen] = useState<string | null>(null)
  const commits = commitsOf(answer)
  // One that a force-push took away counts as all of them.
  const commit = commits.find(({ sha }) => sha === chosen)

  const { isViewed, hasChanged, tick } = useTicks(worker, item.id, setNotice)
  const code = useCodeFiles(worker, item.id, head, commit?.sha, visible)
  const { query, files, problem, first, whole, said, large, load } = code
  const read: ReadDiff = whole ?? { head_sha: head ?? '' }
  const written = useDrafts(drafts)
  const hideWhitespace = whitespace ?? prefs.diffIgnoreWhitespace
  const { items, lost, writingIsLost, again } = useCodeItems({
    files,
    large,
    threads: said.threads,
    drafts: commit ? NO_DRAFTS : written,
    read,
    folds,
    hideWhitespace,
    startsFolded: prefs.diffFilesCollapsed,
    isViewed,
    hasChanged,
  })

  // One with a conversation or words of one's own is never out of sight, and
  // doesn't go while somebody reads it: a comment that was sent takes a moment.
  const [stay] = useState(() => new Set<string>())
  for (const { id, file, annotations } of items)
    if (
      file.open_threads ||
      annotations?.some(({ metadata }) => metadata.why === undefined)
    )
      stay.add(id)
  // Also one whose line a push took away.
  for (const { on } of written.comments) stay.add(on.path)
  const tests = useMemo(
    () =>
      new Set(
        files.map(({ path }) => path).filter((path) => isTestChangedFile(path)),
      ),
    [files],
  )
  // One that is ticked here stays where it is until the item is opened again: it would
  // pull the code away from under somebody's eyes.
  const [ticked, setTicked] = useState<ReadonlySet<string>>(new Set())
  const isHiddenTest = ({ path }: ChangedFile) =>
    prefs.diffHideTestFiles && tests.has(path) && !stay.has(path)
  // One commit alone has no ticks.
  const isHiddenViewed = (file: ChangedFile) =>
    prefs.diffHideViewedFiles &&
    !commit &&
    isViewed(file) &&
    !ticked.has(file.path) &&
    !stay.has(file.path)
  // The count of viewed files goes by all but the hidden tests.
  const counted = files.filter((file) => !isHiddenTest(file))
  const shown = counted.filter((file) => !isHiddenViewed(file))

  const commitMenu = (
    <CommitMenu
      commits={commits}
      more={!!answer.earlier}
      chosen={commit}
      onChoose={(sha) => {
        setChosen(sha)
        setInView(null)
        setNotice(null)
      }}
    />
  )
  const nothing = !first ? (
    problem ? (
      <CodeUnavailable
        problem={problem}
        item={item}
        onRetry={() => void query.refetch()}
      />
    ) : head === undefined ? (
      <EmptyState
        title="No code to show"
        description="The service doesn’t say which commit this is about."
      />
    ) : (
      <Loading />
    )
  ) : files.length === 0 &&
    !query.hasNextPage &&
    first.problems.length === 0 ? (
    <EmptyState
      title="No file has changed"
      description={
        commit
          ? 'This commit changes no file.'
          : 'Both branches have the same files.'
      }
    />
  ) : null
  if (!first || nothing)
    return (
      <div className="flex h-full min-h-0 flex-1 flex-col">
        {/* Out of a commit that can't be read, back to all of them. */}
        {commit ? <div className="shrink-0 px-3 py-2">{commitMenu}</div> : null}
        <div className="min-h-0 flex-1 overflow-y-auto">{nothing}</div>
      </div>
    )

  const way = wayToComment(answer.can)
  // Its lines have other numbers than those of the whole change.
  const canComment = way !== null && !way.action.blocked && !commit
  const fold = (path: string, folded: boolean) =>
    setFolds((now) => withFold(now, path, folded))
  const select = (path: string) => {
    // It has to be open before the viewer can say where it begins.
    flushSync(() => {
      fold(path, false)
      setInView(path)
    })
    view.current?.goTo(path)
  }
  const context: Code = {
    answer,
    drafts,
    read,
    again,
    canComment: canComment && !written.writing,
    fold,
    tick: (file, viewed) => {
      setNotice(null)
      // Folds and unfolds with the tick, also where all of them are folded.
      setFolds((now) => {
        const own = new Map(now.own)
        own.delete(file.path)
        return now.all === null && !prefs.diffFilesCollapsed
          ? { ...now, own }
          : withFold(now, file.path, viewed)
      })
      setTicked((now) => new Set(now).add(file.path))
      tick(file, viewed)
    },
    load,
    choose: (path) => {
      flushSync(() => fold(path, false))
      view.current?.choose(path)
    },
    next: {
      more: query.hasNextPage,
      loading: query.isFetchingNextPage,
      failed: query.isFetchNextPageError ? (problem?.message ?? '') : null,
      load: () => void query.fetchNextPage(),
      loaded: files.length,
    },
  }

  const comment = (path: string, range: SelectedLineRange) => {
    const file = items.find(({ id }) => id === path)?.file
    const found = file && onOf(file, range, first)
    setNotice(
      found
        ? null
        : 'A comment goes on lines of one changed part, not around it.',
    )
    if (found)
      changeDrafts(drafts, (now) => ({
        ...now,
        writing: { ...found, body: '' },
      }))
  }
  const loadLines = async (diff: FileDiffMetadata) => {
    try {
      const { kind, text } = await callWorker<FileAnswer>(worker, 'file', {
        id: item.id,
        path: diff.name,
        head_sha: first.head_sha,
        side: 'new',
      })
      if (kind !== 'text' || text == null) throw new Error(`It is ${kind}.`)
      return {
        oldFile: {
          name: diff.prevName ?? diff.name,
          contents: oldTextOf(diff, text),
        },
        newFile: { name: diff.name, contents: text },
      }
    } catch (error) {
      setNotice(`The other lines of ${diff.name} couldn’t be read.`)
      throw error
    }
  }

  const tree = {
    files: shown,
    current: inView ?? shown[0]?.path ?? null,
    isViewed,
    onSelect: select,
  }
  // Not when only the next part failed: that is said at the end.
  const place = JSON.stringify([worker, item.id, commit?.sha ?? null])
  const isOldCode = problem !== null && !query.isFetchNextPageError
  const hasTicks = files.some((file) => findAction(file.can, 'view_file'))
  const listed = new Set(shown.map(({ path }) => path))
  const shownItems = items.filter(({ id }) => listed.has(id))
  const allFolded =
    shownItems.length > 0 && shownItems.every(({ collapsed }) => collapsed)
  return (
    <CodeContext value={context}>
      <div ref={placeRef} className="flex h-full min-h-0 flex-1 flex-col">
        <CodeToolbar
          tree={tree}
          files={files}
          commits={commitMenu}
          total={knownTotal(query.data?.pages ?? [], files.length)}
          size={(commit ? null : item.size) ?? sizeOf(files)}
          viewed={
            hasTicks
              ? {
                  count: counted.filter(isViewed).length,
                  of: counted.length < files.length ? counted.length : null,
                }
              : null
          }
          narrow={narrow}
          treeOpen={treeOpen}
          onTreeOpen={setTreeOpen}
          allFolded={allFolded}
          onFoldAll={(all) => {
            view.current?.forgetPlace()
            setFolds({ all, own: new Map() })
          }}
          wrap={wrap}
          onWrap={setWrap}
          hideWhitespace={hideWhitespace}
          onHideWhitespace={setWhitespace}
          onHideViewed={(hide) => {
            // Asked for now, so those ticked before go as well.
            setTicked(new Set())
            setPrefs({ diffHideViewedFiles: hide })
          }}
        />
        <Troubles
          texts={[
            ...[...(query.data?.pages ?? []), said].flatMap(({ problems }) =>
              problems.map(({ message }) => message),
            ),
            ...(said.late
              ? [`Read a while ago: ${said.late.problem.message}`]
              : []),
            ...(isOldCode && !isMoved(problem)
              ? [`This may be old: ${problem.message}`]
              : []),
            ...(said.failed && !isMoved(said.failed)
              ? [`The conversations may be old: ${said.failed.message}`]
              : []),
            // Above the tabs it says so, with the way to load them.
            ...((isMoved(problem) || isMoved(said.failed)) && !moved
              ? ['New commits were pushed. Look again to load them.']
              : []),
            ...(notice ? [notice] : []),
          ]}
          onRetry={
            (isOldCode && !isMoved(problem)) ||
            (said.failed && !isMoved(said.failed))
              ? () => {
                  if (isOldCode) void query.refetch()
                  if (said.failed) said.readAgain()
                }
              : undefined
          }
        />
        <LostThreads threads={lost} missing={said.missing} />
        <div className="flex min-h-0 flex-1">
          {shown.length === 0 && files.length > 0 && !query.hasNextPage ? (
            files.some(
              (file) => isHiddenViewed(file) && !isHiddenTest(file),
            ) ? (
              <EmptyState
                title="Nothing is left to view"
                description={
                  files.some(isHiddenTest)
                    ? 'Viewed files and test files are hidden.'
                    : 'Viewed files are hidden.'
                }
                action={{
                  label: 'Show viewed files',
                  onClick: () => setPrefs({ diffHideViewedFiles: false }),
                }}
              />
            ) : (
              <EmptyState
                title="Only test files have changed"
                description="They are hidden."
                action={{
                  label: 'Show test files',
                  onClick: () => setPrefs({ diffHideTestFiles: false }),
                }}
              />
            )
          ) : (
            <DiffView
              key={place}
              ref={view}
              place={place}
              items={shownItems}
              wrap={wrap}
              canComment={context.canComment}
              onComment={comment}
              onInView={setInView}
              loadLines={commit ? null : loadLines}
            />
          )}
          {treeOpen && !narrow ? (
            <div className="w-72 shrink-0 overflow-y-auto border-l border-border p-1.5">
              <FileTree {...tree} />
            </div>
          ) : null}
        </div>
        <ReviewBar
          way={way}
          writingIsLost={writingIsLost || (!!commit && !!written.writing)}
        />
      </div>
    </CodeContext>
  )
}

/** `null` when one of them isn't counted: too small a number would be wrong. */
function sizeOf(files: readonly ChangedFile[]) {
  const sum = { additions: 0, deletions: 0 }
  for (const file of files) {
    if (!isCounted(file)) return null
    sum.additions += file.additions
    sum.deletions += file.deletions
  }
  return sum
}

/** Reading the same commit again can't help. */
const isMoved = (problem: Problem | null | undefined) =>
  problem?.code === 'head_moved' || problem?.code === 'base_moved'

function Troubles({
  texts,
  onRetry,
}: {
  texts: string[]
  onRetry?: () => void
}) {
  if (texts.length === 0) return null
  return (
    <div
      role="alert"
      className="flex shrink-0 items-center gap-2 border-b border-border bg-warn-muted px-3 py-2 text-xs text-ink"
    >
      <div className="min-w-0 flex-1 break-words">
        {[...new Set(texts)].map((text) => (
          <p key={text}>{text}</p>
        ))}
      </div>
      {onRetry ? (
        <Button size="xs" variant="secondary" onClick={onRetry}>
          Try again
        </Button>
      ) : null}
    </div>
  )
}

function Loading() {
  return (
    <div role="status" aria-label="Reading the code" className="p-3">
      {[1, 2, 3].map((part) => (
        <div key={part} className="mb-4 flex flex-col gap-2">
          <Skeleton className="h-5 w-1/2" />
          <Skeleton className="h-24 w-full" />
        </div>
      ))}
    </div>
  )
}
