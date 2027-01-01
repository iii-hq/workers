/* The Timeline view: every Harness turn of the chat this page follows,
   newest first, each a folder-like group named after the message that
   started it, holding the files the turn changed. Changes made by
   sub-agents the turn spawned are already folded into it by the worker;
   a row tells which agent did the typing. Clicking a file opens that
   turn's diff of it as a tab; a turn or a single file can be rolled back
   from the worker's pre-image store. */

import { ConfirmDialog, EmptyState, IconButton } from '@iii-dev/console-ui'
import { Bot, ChevronDown, ChevronRight, FolderTree, List, RefreshCw, Undo2 } from '@iii-workers/icons'
import { memo, useCallback, useEffect, useState } from 'react'
import { ChangeEntries, treeInset } from './ChangeEntries'
import { readScmViewMode, relativeDisplayPath, type ScmViewMode, writeScmViewMode } from './scm-view'
import { FileTypeIcon } from './file-type-icon'
import { basename, dirname } from './paths'
import { relativeToRoot, type SessionTurnSummary, turnLabel, turnTitle } from './turns'
import { ViewHeader } from './ViewHeader'

interface TimelineTabProps {
  turns: readonly SessionTurnSummary[]
  root: string
  hasSession: boolean
  runningTurnId: string | null
  /** The diff tab in front: which turn and file it shows, if any. */
  activeTurnId: string | null
  activePath: string | null
  reverting: string | null
  note: string | null
  onRefresh: () => void
  onOpenFile: (turnId: string, relPath: string, pin: boolean) => void
  onOpenWorkingFile: (relPath: string) => void
  onRevertTurn: (turnId: string) => void
  onRevertFile: (turnId: string, absPath: string) => void
}

function kindLetter(kind: string): string {
  switch (kind) {
    case 'created':
      return 'A'
    case 'deleted':
      return 'D'
    case 'moved':
      return 'R'
    default:
      return 'M'
  }
}

function kindStatus(kind: string): string {
  switch (kind) {
    case 'created':
      return 'added'
    case 'deleted':
      return 'deleted'
    case 'moved':
      return 'renamed'
    default:
      return 'modified'
  }
}

const VIEW_STORAGE_KEY = 'iii::ide::timeline-view-mode'

type PendingRevert =
  | { kind: 'turn'; turnId: string; title: string; count: number }
  /** `count` is the turn's here too. */
  | { kind: 'file'; turnId: string; path: string; count: number }

/** `MAX_FILES_PER_TURN` in the worker: from here on a record may lack some. */
const FULL_RECORD = 400

/** What a revert does, for the question before it. */
export function revertText(kind: PendingRevert['kind'], count: number): string {
  const full = count >= FULL_RECORD
  if (kind === 'file') {
    return full
      ? 'The file goes back to how it was before this turn. This turn changed so many files that some may not be recorded, so a file it created may stay, as it was before the first recorded edit. Later edits to it are lost.'
      : 'The file goes back to how it was before this turn. Later edits to it are lost.'
  }
  return full
    ? `The recorded files go back to how they were before the turn: ${count} files. This turn changed so many files that some may not be recorded, so a file it created may stay. Edits made after the turn to the same files are lost.`
    : `Every file this turn changed goes back to how it was before the turn: ${count} ${count === 1 ? 'file' : 'files'}. Edits made after the turn to the same files are lost.`
}

function TimelineTabView({
  turns,
  root,
  hasSession,
  runningTurnId,
  activeTurnId,
  activePath,
  reverting,
  note,
  onRefresh,
  onOpenFile,
  onOpenWorkingFile,
  onRevertTurn,
  onRevertFile,
}: TimelineTabProps) {
  // Stable, so each turn's file tree is built once, not on every render.
  const pathOf = useCallback((file: { path: string }) => relativeToRoot(file.path, root), [root])
  const [viewMode, setViewMode] = useState(() => readScmViewMode(VIEW_STORAGE_KEY))
  const toggleViewMode = () => {
    const next = viewMode === 'list' ? 'tree' : 'list'
    setViewMode(next)
    writeScmViewMode(next, VIEW_STORAGE_KEY)
  }
  const [collapsed, setCollapsed] = useState<ReadonlySet<string>>(new Set())
  const [pending, setPending] = useState<PendingRevert | null>(null)

  // Groups open by default; the ones the user closed stay closed. A turn
  // that starts running while an older one was collapsed still opens.
  const newest = turns[0]?.turn_id ?? null
  useEffect(() => {
    if (newest === null) return
    setCollapsed((previous) => {
      if (!previous.has(newest)) return previous
      const next = new Set(previous)
      next.delete(newest)
      return next
    })
  }, [newest])

  const toggle = useCallback(
    (turnId: string) =>
      setCollapsed((previous) => {
        const next = new Set(previous)
        if (next.has(turnId)) next.delete(turnId)
        else next.add(turnId)
        return next
      }),
    [],
  )

  return (
    <div className="shui-timeline">
      <ViewHeader
        title="Timeline"
        detail={turns.length > 0 ? `${turns.length} ${turns.length === 1 ? 'turn' : 'turns'}` : undefined}
        actions={
          <>
            <IconButton label={viewMode === 'list' ? 'View as Tree' : 'View as List'} onClick={toggleViewMode}>
              {viewMode === 'list' ? <FolderTree aria-hidden /> : <List aria-hidden />}
            </IconButton>
            <IconButton label="Refresh timeline" onClick={onRefresh}>
              <RefreshCw aria-hidden />
            </IconButton>
          </>
        }
      />
      {!hasSession ? (
        <div className="shui-side-empty">
          <EmptyState title="No chat" description="Open this page beside a chat to follow its turns." />
        </div>
      ) : turns.length === 0 ? (
        <div className="shui-side-empty">
          <EmptyState title="No changes yet" description="No turn has changed files yet." />
        </div>
      ) : (
        <div className="shui-timeline-list">
          {turns.map((turn, index) => {
            const activeTurn = activeTurnId === turn.turn_id
            return (
              <TurnSection
                key={turn.turn_id}
                turn={turn}
                ordinal={turns.length - index}
                open={!collapsed.has(turn.turn_id)}
                running={runningTurnId === turn.turn_id || turn.ended_at == null}
                activeTurn={activeTurn}
                activePath={activeTurn ? activePath : null}
                locked={reverting !== null}
                viewMode={viewMode}
                root={root}
                pathOf={pathOf}
                onToggle={toggle}
                onOpenFile={onOpenFile}
                onOpenWorkingFile={onOpenWorkingFile}
                onRevert={setPending}
              />
            )
          })}
        </div>
      )}
      {note ? (
        <div className={`shui-scm-note${note.includes('could not') || note.includes('failed') ? ' warn' : ''}`} role="status">
          {note}
        </div>
      ) : null}
      <ConfirmDialog
        open={pending !== null}
        onOpenChange={(open) => {
          if (!open) setPending(null)
        }}
        title={pending?.kind === 'turn' ? `Revert "${pending.title}"?` : `Revert ${pending ? basename(pending.path) : ''}?`}
        description={revertText(pending?.kind ?? 'file', pending?.count ?? 0)}
        confirmLabel={pending?.kind === 'turn' ? 'Revert turn' : 'Revert file'}
        onConfirm={() => {
          const target = pending
          setPending(null)
          if (!target) return
          if (target.kind === 'turn') onRevertTurn(target.turnId)
          else onRevertFile(target.turnId, target.path)
        }}
        onCancel={() => setPending(null)}
      />
    </div>
  )
}

/** One turn and its files. Memoized, and given the active file only when
    it is the active turn, so a list read that changes the running turn or a
    click on another turn's file leaves the other turns alone. */
const TurnSection = memo(function TurnSection({
  turn,
  ordinal,
  open,
  running,
  activeTurn,
  activePath,
  locked,
  viewMode,
  root,
  pathOf,
  onToggle,
  onOpenFile,
  onOpenWorkingFile,
  onRevert,
}: {
  turn: SessionTurnSummary
  ordinal: number
  open: boolean
  running: boolean
  activeTurn: boolean
  activePath: string | null
  /** A revert is under way: none other may start. */
  locked: boolean
  viewMode: ScmViewMode
  root: string
  pathOf: (file: { path: string }) => string | null
  onToggle: (turnId: string) => void
  onOpenFile: (turnId: string, relPath: string, pin: boolean) => void
  onOpenWorkingFile: (relPath: string) => void
  onRevert: (pending: PendingRevert) => void
}) {
  const title = turnTitle(turn, ordinal)
  const meta = turnLabel(turn)
  return (
    <section
      className={`shui-timeline-turn${activeTurn ? ' active' : ''}${running ? ' running' : ''}${open ? ' open' : ''}`}
    >
      <div className="shui-timeline-turn-head">
        <button
          type="button"
          className="shui-timeline-turn-main"
          aria-expanded={open}
          onClick={() => onToggle(turn.turn_id)}
          title={`${title}\n${meta}\n${turn.turn_id}`}
        >
          {open ? <ChevronDown aria-hidden className="chevron" /> : <ChevronRight aria-hidden className="chevron" />}
          <span className="label">{title}</span>
          <span className="meta">{meta}</span>
          {running ? <span className="pill">running</span> : null}
        </button>
        <span className="shui-view-actions">
          <IconButton
            label="Revert this turn"
            disabled={locked || running || turn.file_count === 0}
            onClick={() => onRevert({ kind: 'turn', turnId: turn.turn_id, title, count: turn.file_count })}
          >
            <Undo2 aria-hidden />
          </IconButton>
        </span>
      </div>
      {open ? (
        <div className="shui-timeline-files">
          {turn.files.length === 0 ? (
            <div className="shui-scm-empty">{running ? 'no file changes yet' : 'no file changes'}</div>
          ) : (
            <ChangeEntries entries={turn.files} mode={viewMode} outsideRoot={root} getPath={pathOf} renderEntry={(file, depth) => {
              const rel = relativeToRoot(file.path, root)
              const shown = rel ?? relativeDisplayPath(file.path, root)
              const agentName = file.agent ? (file.agent.name ?? 'sub-agent') : null
              const isActive = activeTurn && rel !== null && activePath === rel
              return (
                <div
                  key={file.path}
                  className={`shui-scm-row${isActive ? ' active' : ''}${rel === null ? ' outside' : ''}`}
                  data-status={kindStatus(file.kind)}
                  // the main button's own 20px padding is the caret's place
                  style={viewMode === 'tree' ? { paddingLeft: treeInset(depth) } : undefined}
                >
                  <button
                    type="button"
                    className="shui-scm-row-main"
                    disabled={rel === null}
                    title={
                      rel === null
                        ? `${file.path} (outside this folder)`
                        : agentName
                          ? `${file.path}\nchanged by ${agentName}`
                          : file.path
                    }
                    onClick={() => {
                      if (rel !== null) onOpenFile(turn.turn_id, rel, false)
                    }}
                    onDoubleClick={() => {
                      if (rel !== null) onOpenFile(turn.turn_id, rel, true)
                    }}
                  >
                    <FileTypeIcon path={shown} className="file-icon" />
                    <span className="name">{basename(shown)}</span>
                    {viewMode === 'list' && dirname(shown) ? <span className="dir">{dirname(shown)}</span> : null}
                    {agentName ? (
                      <span className="shui-agent-tag" title={`changed by ${agentName}`}>
                        <Bot aria-hidden />
                        {agentName}
                      </span>
                    ) : null}
                  </button>
                  <span className="shui-scm-row-actions">
                    {rel !== null && file.kind !== 'deleted' ? (
                      <IconButton label="Open the file" onClick={() => onOpenWorkingFile(rel)}>
                        <FileTypeIcon path={shown} className="file-icon" />
                      </IconButton>
                    ) : null}
                    <IconButton
                      label="Revert this file"
                      disabled={locked || running}
                      onClick={() => onRevert({ kind: 'file', turnId: turn.turn_id, path: file.path, count: turn.file_count })}
                    >
                      <Undo2 aria-hidden />
                    </IconButton>
                  </span>
                  <span className="shui-scm-status" title={kindStatus(file.kind)}>
                    {kindLetter(file.kind)}
                  </span>
                </div>
              )
            }} />
          )}
        </div>
      ) : null}
    </section>
  )
})

/** Memoized: the page re-renders often, and this only when its props change. */
export const TimelineTab = memo(TimelineTabView)
