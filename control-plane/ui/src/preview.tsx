/**
 * The command preview as a blast radius (work-B §7): what an action would
 * change, drawn as the blast lens and four count tiles before anything
 * happens, then confirmed or cancelled. Nothing runs on the first click.
 *
 * Props of `PreviewHost`: `request` (null = closed), `known`, `projects`, the
 * `on*` navigation callbacks, and `placement`: 'dialog' (default; a bottom
 * sheet on a phone) or 'inline' (an `aside` the Work tab places in its side
 * panel or drill-in; closing it clears the request).
 */

import {
  BottomSheet,
  BottomSheetContent,
  BottomSheetDescription,
  BottomSheetTitle,
  Button,
  Checkbox,
  Chip,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  type Host,
  Skeleton,
  StatusPanel,
  useConfirm,
} from '@iii-dev/console-ui'
import { errorCode, errorMessage, formatBytes } from '@iii-dev/console-ui/format'
import { Ban, CircleStop, Link, Pause, Play, TriangleAlert } from '@iii-workers/icons'
import { useCallback, useEffect, useMemo, useReducer, useRef, useState } from 'react'
import { executePreview, requestPreview } from './api'
import { useIsPhone } from './media'
import { Lens } from './lens'
import {
  actionWord,
  failedResults,
  kindWord,
  nothingToDoText,
  previewReducer,
  type PreviewState,
  previewView,
  skipReason,
} from './model'
import {
  blastLens,
  blastTiles,
  willWord,
  deletesItem,
  DELETES_SCHEDULE,
  bulkNote,
  confirmLabel,
  doneHeadline,
  isDestructive,
  previewHeadline,
  progressive,
  refusalCopy,
  sharedNote,
} from './model-detail'
import type { ActivitySummary, PreviewItem, PreviewRequest, ProjectRow } from './types'
import { CountTile } from './ui'

export interface PreviewControls {
  state: PreviewState
  includeShared: boolean
  setIncludeShared: (next: boolean) => void
  confirm: () => void
  again: () => void
}

/** Runs one preview and its confirmation; settles through `onSettled` when the command changed something. */
export function usePreview(host: Host, request: PreviewRequest | null, onSettled: () => void): PreviewControls {
  const [state, dispatch] = useReducer(previewReducer, { phase: 'loading' } as PreviewState)
  const [includeShared, setIncludeShared] = useState(false)
  const [round, setRound] = useState(0)
  const key = useRef<string>('')
  const generation = useRef(0)

  // biome-ignore lint/correctness/useExhaustiveDependencies: a new request or round starts a new preview
  useEffect(() => {
    if (!request) return
    const mine = ++generation.current
    dispatch({ type: 'reset' })
    requestPreview(host.iii, request.action, request.target, includeShared)
      .then((preview) => mine === generation.current && dispatch({ type: 'previewed', preview }))
      .catch((cause) => mine === generation.current && dispatch({ type: 'refused', code: errorCode(cause) ?? 'failed', message: errorMessage(cause) }))
  }, [host, request, includeShared, round])

  useEffect(() => {
    if (!request) {
      generation.current++
      setIncludeShared(false)
    }
  }, [request])

  const confirm = useCallback(() => {
    if (state.phase !== 'ready') return
    const preview = state.preview
    dispatch({ type: 'confirm' })
    key.current = `${preview.preview_id}:${Date.now().toString(36)}`
    executePreview(host.iii, preview.preview_id, key.current)
      .then((answer) => {
        if ('preview' in answer && answer.status === 'preview_stale') dispatch({ type: 'stale', preview: answer.preview })
        else {
          dispatch({ type: 'executed', command: answer as import('./types').Command })
          onSettled()
        }
      })
      .catch((cause) => dispatch({ type: 'refused', code: errorCode(cause) ?? 'failed', message: errorMessage(cause) }))
  }, [host, state, onSettled])

  return { state, includeShared, setIncludeShared, confirm, again: () => setRound((r) => r + 1) }
}

const ACTION_ICON = { stop: CircleStop, close: CircleStop, pause: Pause, resume: Play, run: Play } as const

function ItemList({ title, items, note }: { title: string; items: PreviewItem[]; note: (item: PreviewItem) => string | null }) {
  if (items.length === 0) return null
  const shown = items.slice(0, 6)
  return (
    <div className="cp-ui-itemlist">
      <span className="iii-ui-eyebrow">{`${title} · ${items.length}`}</span>
      <ul>
        {shown.map((item) => (
          <li key={item.activity_id}>
            <span>{item.label ? `${item.label} · ${item.name}` : item.name}</span>
            {note(item) && <span className="cp-ui-meta">{note(item)}</span>}
          </li>
        ))}
        {items.length > shown.length && <li className="cp-ui-meta">+{items.length - shown.length} more</li>}
      </ul>
    </div>
  )
}

export function PreviewPanel({
  request,
  controls,
  known,
  projects,
  onClose,
  onOpenHistory,
  onOpenPolicies,
  onOpenAttention,
}: {
  request: PreviewRequest
  controls: PreviewControls
  known: Map<string, ActivitySummary>
  projects: ProjectRow[]
  onClose: () => void
  onOpenHistory: () => void
  onOpenPolicies: () => void
  onOpenAttention: () => void
}) {
  const { state } = controls
  const { confirm: ask, dialog } = useConfirm()
  const preview = 'preview' in state ? state.preview : null
  const view = useMemo(() => (preview ? previewView(preview) : null), [preview])
  const targetId = request.target.activity_id ?? null
  const target = targetId ? known.get(targetId) : undefined
  const lens = useMemo(() => {
    if (!preview || !targetId) return null
    const names = new Map([...known].map(([id, a]) => [id, { label: a.label, kind: a.kind }]))
    return blastLens(preview, targetId, target?.label ?? request.title, names)
  }, [preview, targetId, known, target, request.title])
  const projectName = target?.project_id ? projects.find((p) => p.id === target.project_id)?.name : null
  const Icon = ACTION_ICON[request.action as keyof typeof ACTION_ICON] ?? Ban
  const word = actionWord(request.action)
  const headline = previewHeadline(request.action, request.target, request.title)
  const note = bulkNote(request.target)
  const destructive = isDestructive(request.action)

  const toggleShared = async (next: boolean) => {
    if (!next) {
      controls.setIncludeShared(false)
      return
    }
    const first = preview?.kept_shared[0]
    const agreed = await ask({
      title: 'Include shared work?',
      description: first
        ? `The ${first.label ?? 'work'} ${first.name} is used by other work. Stopping it breaks what depends on it.`
        : 'Some work is used by other work. Stopping it breaks what depends on it.',
      confirmLabel: `Include and ${request.action}`,
      tone: 'danger',
    })
    if (agreed) controls.setIncludeShared(true)
  }

  const finished = state.phase === 'done'
  const deletes = preview?.will_apply.some((i) => deletesItem(i, request.action, known.get(i.activity_id)?.kind)) ?? false
  const counts = view?.counts
  const tiles = preview ? blastTiles(preview, request.action, view?.memoryBytes != null ? `${formatBytes(view.memoryBytes)} in use` : null) : []
  const TILE_ICON = { stop: Icon, keep: Link, aff: TriangleAlert, skip: Ban } as const
  const delta = state.phase === 'ready' ? state.changed : null
  return (
    <div className="cp-ui-pv" role="group" aria-label={headline}>
      <header className="cp-ui-pv-h">
        <span className={`cp-ui-pv-i ${destructive ? 'is-alert' : ''}`}>
          <Icon size={16} />
        </span>
        <h3>{headline}</h3>
        {projectName && <Chip>{projectName}</Chip>}
        {preview?.requires_approval && <Chip tone="warning">Needs your approval</Chip>}
      </header>

      {state.phase === 'loading' && (
        <div className="cp-ui-pv-b" role="status" aria-label="Working out what this affects">
          <p className="cp-ui-meta">Working out what this affects…</p>
          {!finished && deletes && <StatusPanel variant="info" headline="Deletes the saved schedule" detail="It will not run again." />}

          <div className="cp-ui-cts is-two">
            {[0, 1, 2, 3].map((i) => (
              <Skeleton key={i} className="cp-ui-sk is-tile" />
            ))}
          </div>
          <footer className="cp-ui-pv-f">
            <span className="cp-ui-sp" />
            <Button variant="ghost" onClick={onClose}>
              Cancel
            </Button>
            <Button variant={destructive ? 'destructive' : 'primary'} disabled>
              {word}
            </Button>
          </footer>
        </div>
      )}

      {state.phase === 'refused' && (
        <div className="cp-ui-pv-b">
          {(() => {
            const text = refusalCopy(state.code, state.message, request.action, target ? kindWord(target.kind) : request.title)
            return (
              <StatusPanel
                variant="alert"
                role="alert"
                icon={<Ban size={16} />}
                headline={text.headline}
                detail={text.detail}
                action={
                  text.next === 'policies' ? (
                    <Button size="sm" variant="secondary" onClick={onOpenPolicies}>
                      Open Policies
                    </Button>
                  ) : text.next === 'again' ? (
                    <Button size="sm" variant="secondary" onClick={controls.again}>
                      Preview again
                    </Button>
                  ) : undefined
                }
              />
            )
          })()}
          <footer className="cp-ui-pv-f">
            <span className="cp-ui-sp" />
            <Button variant="ghost" onClick={onClose}>
              Close
            </Button>
          </footer>
        </div>
      )}

      {preview && view && counts && (state.phase === 'ready' || state.phase === 'running' || state.phase === 'done') && (
        <div className="cp-ui-pv-b">
          {note && <p className="cp-ui-desc">{note}</p>}
          {lens && !finished && (
            <div className="cp-ui-pv-lens">
              <Lens lens={lens} onOpen={() => undefined} blast={view.classes} hideOrigin label={`What ${request.action} would touch`} />
            </div>
          )}

          {state.phase === 'ready' && state.changed && (
            <StatusPanel
              variant="warn"
              icon={<TriangleAlert size={16} />}
              headline="Changed since you opened it"
              detail="This is the new preview. Check it before you confirm."
            />
          )}

          {state.phase === 'done' && (
            <>
              {state.outcome === 'completed' && (
                <StatusPanel
                  variant="success"
                  role="status"
                  headline={doneHeadline(request.action, counts.stop)}
                  detail={counts.keep > 0 ? `${counts.keep} kept, still used by other work.` : 'Nothing else was using it.'}
                  action={
                    <Button size="sm" variant="secondary" onClick={onOpenHistory}>
                      Open History
                    </Button>
                  }
                />
              )}
              {(state.outcome === 'partial' || state.outcome === 'failed') &&
                (() => {
                  const failed = failedResults(state.command)
                  const first = failed[0] && preview.will_apply.find((i) => i.activity_id === failed[0].activity_id)
                  return (
                    <StatusPanel
                      variant="warn"
                      role="alert"
                      headline={`${actionWord(request.action)}${request.action === 'stop' ? 'ped' : 'd'} ${Math.max(0, counts.stop - failed.length)} · ${failed.length || counts.stop} didn't ${request.action}`}
                      detail={first ? `${first.label ?? first.name} didn't answer. It still runs.` : failed.map((f) => f.reason).join(' ')}
                      action={
                        <Button size="sm" variant="secondary" onClick={onOpenHistory}>
                          Open History
                        </Button>
                      }
                    />
                  )
                })()}
              {state.outcome === 'awaiting_approval' && (
                <StatusPanel
                  variant="info"
                  role="status"
                  headline="Waiting for your approval"
                  detail="A policy asks for approval before this. Nothing changes until you approve it in Attention."
                  action={
                    <Button size="sm" variant="secondary" onClick={onOpenAttention}>
                      Open Attention
                    </Button>
                  }
                />
              )}
              {state.outcome === 'working' && (
                <StatusPanel variant="info" role="status" headline="Still working" detail="The result appears in History when it settles." />
              )}
            </>
          )}

          {state.phase !== 'done' && view.nothingToDo ? (
            <StatusPanel variant="info" {...nothingToDoText(request.action, view)} />
          ) : null}

          <div className="cp-ui-cts is-two" role="group" aria-label="What this does">
            {tiles.map((t) => {
              const TileIcon = TILE_ICON[t.effect]
              return <CountTile key={t.effect} tone={t.effect} icon={<TileIcon size={16} />} n={t.n} delta={delta?.[t.effect]} word={t.word} hint={t.hint} />
            })}
          </div>

          {!finished && (
            <div className="cp-ui-lists">
              <ItemList
                title={willWord(request.action)}
                items={preview.will_apply}
                note={(i) => (deletesItem(i, request.action, known.get(i.activity_id)?.kind) ? DELETES_SCHEDULE : i.label ? i.name : null)}
              />
              <ItemList
                title="Kept because shared"
                items={preview.kept_shared}
                note={(i) => (i.used_by?.length ? `${i.used_by.length === 1 ? 'used by 1' : `used by ${i.used_by.length}`}` : null)}
              />
              <ItemList title="Lose their target" items={preview.impacted} note={() => 'it uses something that stops'} />
              <ItemList title="Skipped" items={preview.skipped} note={(i) => skipReason(i.why)} />
            </div>
          )}

          {!finished && view.hasShared && (
            <div className="cp-ui-pv-shared">
              <Checkbox
                label="Include shared work"
                checked={controls.includeShared}
                disabled={state.phase === 'running'}
                onChange={(event) => void toggleShared(event.currentTarget.checked)}
              />
              <span className="cp-ui-meta">{sharedNote(preview.kept_shared, request.action)}</span>
            </div>
          )}

          <footer className="cp-ui-pv-f">
            {!finished && <span className="cp-ui-meta">Nothing else changes.</span>}
            <span className="cp-ui-sp" />
            <Button variant="ghost" onClick={onClose} disabled={state.phase === 'running'}>
              {finished ? 'Close' : 'Cancel'}
            </Button>
            {finished && (state.outcome === 'partial' || state.outcome === 'failed') && (
              <Button variant="primary" onClick={controls.again}>
                Try again
              </Button>
            )}
            {!finished && (
              <Button
                variant={destructive ? 'destructive' : 'primary'}
                disabled={state.phase === 'running' || view.nothingToDo}
                onClick={controls.confirm}
              >
                {state.phase === 'running' ? progressive(request.action, counts.stop) : confirmLabel(request.action, counts.stop)}
              </Button>
            )}
          </footer>
        </div>
      )}
      {dialog}
    </div>
  )
}

/** Where a preview lives: an aside the Work tab places (`inline`), else a dialog, a bottom sheet on a phone. Closing it clears the request. */
export function PreviewHost({
  host,
  request,
  known,
  projects,
  onClose,
  onSettled,
  onOpenHistory,
  onOpenPolicies,
  onOpenAttention,
  placement = 'dialog',
}: {
  host: Host
  request: PreviewRequest | null
  known: Map<string, ActivitySummary>
  projects: ProjectRow[]
  onClose: () => void
  onSettled: () => void
  onOpenHistory: () => void
  onOpenPolicies: () => void
  onOpenAttention: () => void
  placement?: 'dialog' | 'inline'
}) {
  const controls = usePreview(host, request, onSettled)
  const phone = useIsPhone()
  if (!request) return null
  const body = (
    <PreviewPanel
      request={request}
      controls={controls}
      known={known}
      projects={projects}
      onClose={onClose}
      onOpenHistory={() => {
        onClose()
        onOpenHistory()
      }}
      onOpenPolicies={() => {
        onClose()
        onOpenPolicies()
      }}
      onOpenAttention={() => {
        onClose()
        onOpenAttention()
      }}
    />
  )
  const title = previewHeadline(request.action, request.target, request.title)
  if (placement === 'inline') {
    return (
      <aside className="cp-ui-pvside" aria-label={title}>
        {body}
      </aside>
    )
  }
  if (phone) {
    return (
      <BottomSheet open onOpenChange={(open) => !open && onClose()}>
        <BottomSheetContent>
          <BottomSheetTitle className="cp-ui-vh">{title}</BottomSheetTitle>
          <BottomSheetDescription className="cp-ui-vh">Nothing changes until you confirm.</BottomSheetDescription>
          <div className="cp-ui-sheet-pad">{body}</div>
        </BottomSheetContent>
      </BottomSheet>
    )
  }
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="cp-ui-pv-dialog">
        <DialogTitle className="cp-ui-vh">{title}</DialogTitle>
        <DialogDescription className="cp-ui-vh">Nothing changes until you confirm.</DialogDescription>
        {body}
      </DialogContent>
    </Dialog>
  )
}
