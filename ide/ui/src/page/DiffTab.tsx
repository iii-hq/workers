/* One diff as a tab: a file against one source (staged, unstaged, a turn,
   a revision, a recorded change) in the console's FileDiff. The header
   carries the same breadcrumbs the editor shows, a chip naming the
   source, the +/- totals, the display options and the verbs that fit
   the source: stage / unstage / discard for the index, revert for a
   turn, a revision picker for compare, and "open the file" everywhere.
   Read-only: editing happens in the file tab. What the body says when it
   has no diff to show takes the pane's one notice shape (`PaneNotice`); a
   caveat above a diff that still renders is the console's `StatusPanel`
   row. */

import {
  Button,
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  FileDiff,
  IconButton,
  Selector,
  StatusPanel,
} from '@iii-dev/console-ui'
import {
  Binary,
  CircleAlert,
  Equal,
  FileImage,
  FileQuestionMark,
  FileStack,
  FileSymlink,
  FileX,
  Info,
  Minus,
  MoreHorizontal,
  Plus,
  RefreshCw,
  Space,
  TriangleAlert,
  Undo2,
  WholeWord,
  WrapText,
} from '@iii-workers/icons'
import { memo, type ReactNode, useEffect, useMemo, useRef, useState } from 'react'
import { Breadcrumbs } from './Breadcrumbs'
import { diffLines, diffTotals } from './diff'
import type { DiffContents, DiffNote } from './diff-load'
import { type DiffSource, diffSourceLabel, diffSourceSides } from './diff-source'
import { imageMimeFromPath } from './file-kinds'
import { type KeptPlaces, keepPlace } from './kept-place'
import { firstChangedLine, gutterLineFromPath, resolveEditorLine } from './open-line'
import { PaneNotice } from './PaneNotice'
import { type WholeFileChange, wholeFileChange, wholeFileLabel } from './review-split'
import type { CompareRefs } from './use-compare-refs'

export interface DiffOptions {
  diffStyle: 'unified' | 'split'
  wordWrap: boolean
  wordDiffs: boolean
  hideWhitespace: boolean
  expandUnchanged: boolean
}

export const DEFAULT_DIFF_OPTIONS: DiffOptions = {
  diffStyle: 'unified',
  wordWrap: true,
  wordDiffs: true,
  hideWhitespace: false,
  expandUnchanged: false,
}

export type DiffTabState =
  | { phase: 'loading' }
  | { phase: 'error'; message: string }
  | { phase: 'ready'; contents: DiffContents }

/** Verbs the page offers for a source; each is optional so a tab in a
    folder without Git simply shows fewer buttons. */
export interface DiffTabActions {
  openFile?: (path: string, line?: number) => void
  stage?: () => void
  unstage?: () => void
  discard?: () => void
  revert?: () => void
  changeRef?: (ref: string) => void
}

interface DiffTabProps {
  /** The header's breadcrumbs, with `onRevealDir`: a preview right under
      its own file list goes without them. */
  rootLabel?: string
  path: string
  source: DiffSource
  /** The turn's title when the source is a turn. */
  sourceTitle?: string
  state: DiffTabState
  options: DiffOptions
  onOptionsChange: (next: DiffOptions) => void
  onReload: () => void
  onRevealDir?: (dir: string) => void
  actions: DiffTabActions
  compareRefs?: CompareRefs
  busy?: boolean
  /** Where this tab was scrolled to, by `placeId`: it comes back there. */
  places?: KeptPlaces
  placeId?: string
}

function normalizedForWhitespace(text: string): string {
  return text
    .split('\n')
    .map((line) => line.trim())
    .join('\n')
}

export function DiffTab({
  rootLabel,
  path,
  source,
  sourceTitle,
  state,
  options,
  onOptionsChange,
  onReload,
  onRevealDir,
  actions,
  compareRefs,
  busy = false,
  places,
  placeId,
}: DiffTabProps) {
  const [menuOpen, setMenuOpen] = useState(false)
  const bodyRef = useRef<HTMLDivElement>(null)
  const contents = state.phase === 'ready' ? state.contents : null
  // Keyed on the two sides, not on the state object: a reload that reads
  // the same bodies back does not run the diff again.
  const text = contents && !contents.binary && !contents.noBaseline ? contents : null
  const oldText = text?.oldContents
  const newText = text?.newContents
  const ops = useMemo(
    () =>
      oldText !== undefined && newText !== undefined
        ? diffLines(
            options.hideWhitespace ? normalizedForWhitespace(oldText) : oldText,
            options.hideWhitespace ? normalizedForWhitespace(newText) : newText,
          )
        : null,
    [oldText, newText, options.hideWhitespace],
  )
  const totals = useMemo(() => (ops ? diffTotals(ops) : null), [ops])
  const wholeFile: WholeFileChange | null =
    contents && ops ? wholeFileChange(contents.oldContents, contents.newContents) : null
  const sides = diffSourceSides(source, sourceTitle)
  const label = diffSourceLabel(source, sourceTitle)

  // A fresh pair starts at the top, or where its tab was left; a reload of
  // the same pair stays.
  const scrollKey = `${path} ${label}`
  // biome-ignore lint/correctness/useExhaustiveDependencies: the key is the pair identity
  useEffect(() => {
    const body = bodyRef.current
    if (body === null) return
    if (places !== undefined && placeId !== undefined) return keepPlace(body, places, placeId)
    body.scrollTo({ top: 0 })
  }, [scrollKey, places, placeId])

  const openFromGutter = (event: React.MouseEvent<HTMLElement>) => {
    if (!actions.openFile || !ops) return
    const target = gutterLineFromPath(event.nativeEvent.composedPath())
    if (target === null) return
    event.preventDefault()
    actions.openFile(path, resolveEditorLine(ops, target))
  }

  // An image opens in the editor's preview; other binaries have nowhere to go.
  const isImage = imageMimeFromPath(path) !== null
  const canOpen = actions.openFile !== undefined && contents !== null && (!contents.binary || isImage)
  const openButton = canOpen ? (
    <Button type="button" variant="ghost" size="sm" onClick={() => actions.openFile?.(path)}>
      <FileSymlink aria-hidden="true" />
      Open the file
    </Button>
  ) : null
  const retryButton = (
    <Button type="button" variant="ghost" size="sm" onClick={onReload}>
      <RefreshCw aria-hidden="true" />
      Try again
    </Button>
  )
  const empty = totals !== null && totals.add === 0 && totals.del === 0
  // Hiding whitespace can empty a diff that is not empty; say so, with the way back.
  const whitespaceOnly =
    empty && options.hideWhitespace && contents !== null && contents.oldContents !== contents.newContents
  return (
    <div className="shui-main-pane shui-diff-tab" data-source={source.type}>
      <div className="shui-editor-head">
        {rootLabel !== undefined && onRevealDir ? (
          <Breadcrumbs path={path} rootLabel={rootLabel} onSelectDir={onRevealDir} />
        ) : null}
        <span className="shui-diff-chip" title={`${sides.old} to ${sides.new}`}>
          {label}
        </span>
        {totals ? (
          <span className="shui-diff-stats">
            <span className="add">+{totals.add}</span>
            <span className="del">-{totals.del}</span>
          </span>
        ) : null}
        <span className="spacer" />
        {source.type === 'compare' && compareRefs && actions.changeRef ? (
          <span className="shui-compare-picker">
            <Selector
              aria-label="Compare with revision"
              value={source.ref}
              groups={compareRefs.groups}
              loading={compareRefs.loading}
              error={compareRefs.error}
              onChange={actions.changeRef}
              onCreate={(query) => actions.changeRef?.(query.trim())}
              createOptionLabel={(query) => `Use revision "${query}"`}
              searchPlaceholder="Branch, tag, commit"
              emptyMessage="no matching revision"
              placeholder={label}
            />
          </span>
        ) : null}
        {actions.stage ? (
          <IconButton label="Stage changes" disabled={busy} onClick={actions.stage}>
            <Plus aria-hidden />
          </IconButton>
        ) : null}
        {actions.unstage ? (
          <IconButton label="Unstage changes" disabled={busy} onClick={actions.unstage}>
            <Minus aria-hidden />
          </IconButton>
        ) : null}
        {actions.discard ? (
          <IconButton label="Discard changes" disabled={busy} onClick={actions.discard}>
            <Undo2 aria-hidden />
          </IconButton>
        ) : null}
        {actions.revert ? (
          <IconButton label="Revert this file to before the turn" disabled={busy} onClick={actions.revert}>
            <Undo2 aria-hidden />
          </IconButton>
        ) : null}
        {canOpen ? (
          <IconButton
            label={ops ? 'Open the file (or click a line number)' : 'Open the file'}
            onClick={() => actions.openFile?.(path, ops ? firstChangedLine(ops) : undefined)}
          >
            <FileSymlink aria-hidden />
          </IconButton>
        ) : null}
        <IconButton label="Reload" onClick={onReload} disabled={state.phase === 'loading'}>
          <RefreshCw aria-hidden />
        </IconButton>
        <DropdownMenu open={menuOpen} onOpenChange={setMenuOpen}>
          <DropdownMenuTrigger asChild>
            <IconButton label="Diff options" className={menuOpen ? 'active' : undefined}>
              <MoreHorizontal aria-hidden />
            </IconButton>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" className="shui-review-menu-content">
            <OptionRow
              label="Split view"
              icon={<FileStack />}
              checked={options.diffStyle === 'split'}
              onChange={(split) => onOptionsChange({ ...options, diffStyle: split ? 'split' : 'unified' })}
            />
            <OptionRow
              label="Word wrap"
              icon={<WrapText />}
              checked={options.wordWrap}
              onChange={(wordWrap) => onOptionsChange({ ...options, wordWrap })}
            />
            <DropdownMenuSeparator />
            <OptionRow
              label="Word diffs"
              icon={<WholeWord />}
              checked={options.wordDiffs}
              onChange={(wordDiffs) => onOptionsChange({ ...options, wordDiffs })}
            />
            <OptionRow
              label="Hide whitespace"
              icon={<Space />}
              checked={options.hideWhitespace}
              onChange={(hideWhitespace) => onOptionsChange({ ...options, hideWhitespace })}
            />
            <OptionRow
              label="Show the whole file"
              icon={<FileStack />}
              checked={options.expandUnchanged}
              onChange={(expandUnchanged) => onOptionsChange({ ...options, expandUnchanged })}
            />
          </DropdownMenuContent>
        </DropdownMenu>
      </div>
      {/* biome-ignore lint/a11y/noStaticElementInteractions: gutter clicks inside the diff open the editor at that line */}
      {/* biome-ignore lint/a11y/useKeyWithClickEvents: the keyboard path is the "open the file" button in the header */}
      <div
        ref={bodyRef}
        className="shui-editor-body shui-diff-body"
        data-keybindings-standdown=""
        onClick={openFromGutter}
      >
        {state.phase === 'loading' ? (
          <div className="shui-side-note">loading diff…</div>
        ) : state.phase === 'error' ? (
          <PaneNotice
            Icon={CircleAlert}
            tone="warn"
            title="This diff could not be loaded"
            path={path}
            detail={state.message}
            actions={retryButton}
          />
        ) : contents === null ? null : contents.binary || contents.noBaseline ? (
          <PaneNotice
            Icon={contents.binary ? (isImage ? FileImage : Binary) : FileQuestionMark}
            tone={contents.note?.tone ?? 'neutral'}
            title={contents.note?.headline ?? (contents.binary ? 'This is a binary file' : 'Nothing to compare')}
            path={path}
            detail={contents.note?.detail}
            actions={
              openButton || contents.note?.tone === 'warn' ? (
                <>
                  {contents.note?.tone === 'warn' ? retryButton : null}
                  {openButton}
                </>
              ) : undefined
            }
          />
        ) : (
          <>
            {contents.note ? <DiffNoteRow note={contents.note} /> : null}
            {whitespaceOnly ? (
              <PaneNotice
                Icon={Space}
                title="Only whitespace changed"
                path={path}
                detail="Hide whitespace is on, so the diff has nothing to show."
                actions={
                  <>
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      onClick={() => onOptionsChange({ ...options, hideWhitespace: false })}
                    >
                      <Space aria-hidden="true" />
                      Show whitespace
                    </Button>
                    {openButton}
                  </>
                }
              />
            ) : empty ? (
              <PaneNotice
                Icon={Equal}
                title="No line changes"
                path={path}
                detail={`Nothing differs between ${sides.old} and ${sides.new}.`}
                actions={openButton}
              />
            ) : options.diffStyle === 'split' && wholeFile !== null ? (
              <WholeFileSplit
                change={wholeFile}
                lines={wholeFile === 'deleted' ? (totals?.del ?? 0) : (totals?.add ?? 0)}
              >
                <StableFileDiff
                  key="whole-file"
                  path={path}
                  oldContents={contents.oldContents}
                  newContents={contents.newContents}
                  diffStyle="unified"
                  wordWrap={options.wordWrap}
                  wordDiffs={false}
                  hideWhitespace={options.hideWhitespace}
                  expandUnchanged={options.expandUnchanged}
                />
              </WholeFileSplit>
            ) : (
              <StableFileDiff
                key={options.diffStyle}
                path={path}
                oldContents={contents.oldContents}
                newContents={contents.newContents}
                diffStyle={options.diffStyle}
                wordWrap={options.wordWrap}
                wordDiffs={options.wordDiffs}
                hideWhitespace={options.hideWhitespace}
                expandUnchanged={options.expandUnchanged}
              />
            )}
          </>
        )}
      </div>
    </div>
  )
}

/** Takes the plain values, so an unchanged diff skips the render and
    Pierre's layout pass that comes with it. (An older console's FileDiff
    also re-diffs whenever its file objects are new, which an inline
    `{ name, contents }` is on every render.) */
const StableFileDiff = memo(function StableFileDiff({
  path,
  oldContents,
  newContents,
  diffStyle,
  wordWrap,
  wordDiffs,
  hideWhitespace,
  expandUnchanged,
}: {
  path: string
  oldContents: string
  newContents: string
  diffStyle: 'split' | 'unified'
  wordWrap: boolean
  wordDiffs: boolean
  hideWhitespace: boolean
  expandUnchanged: boolean
}) {
  return (
    <FileDiff
      oldFile={{ name: path, contents: oldContents }}
      newFile={{ name: path, contents: newContents }}
      diffStyle={diffStyle}
      overflow={wordWrap ? 'wrap' : 'scroll'}
      lineDiffType={wordDiffs ? 'word-alt' : 'none'}
      ignoreWhitespace={hideWhitespace}
      expandUnchanged={expandUnchanged}
      disableFileHeader
      className="shui-review-diff"
    />
  )
})

/** A caveat above a diff that still renders: the console's status row,
    warn when the diff shows more or less than the source promises. */
function DiffNoteRow({ note }: { note: DiffNote }) {
  const warn = note.tone === 'warn'
  return (
    <StatusPanel
      className="shui-diff-note"
      variant={warn ? 'warn' : 'info'}
      icon={warn ? <TriangleAlert className="w-full h-full" /> : <Info className="w-full h-full" />}
      headline={note.headline}
      detail={note.detail}
    />
  )
}

function OptionRow({
  label,
  icon,
  checked,
  onChange,
}: {
  label: string
  icon: ReactNode
  checked: boolean
  onChange: (checked: boolean) => void
}) {
  return (
    <DropdownMenuCheckboxItem
      className="shui-review-option"
      checked={checked}
      onCheckedChange={onChange}
      /* Several toggles per visit: the menu stays open across changes. */
      onSelect={(event) => event.preventDefault()}
    >
      <span className="menu-icon" aria-hidden>
        {icon}
      </span>
      <span>{label}</span>
    </DropdownMenuCheckboxItem>
  )
}

/** Split layout for a file that exists on one side only: the diff in that
    column, a placeholder in the other, so split never collapses to unified. */
function WholeFileSplit({ change, lines, children }: { change: WholeFileChange; lines: number; children: ReactNode }) {
  const label = wholeFileLabel(change, lines)
  const placeholder = (
    <div className="shui-whole-file-side">
      <div className="shui-whole-file-placeholder" role="status">
        <FileX aria-hidden />
        <span className="shui-whole-file-title">{label.title}</span>
        <span className="shui-whole-file-detail">{label.detail}</span>
      </div>
    </div>
  )
  return (
    <div className="shui-whole-file-split" data-change={change}>
      {change === 'deleted' ? children : placeholder}
      {change === 'deleted' ? placeholder : children}
    </div>
  )
}
