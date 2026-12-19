/**
 * The command preview: what an action would change, shown as a blast radius on
 * the map before anything happens, then confirmed or cancelled. Red stops,
 * ink is kept because shared work uses it, amber loses its target, grey is
 * skipped.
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
import { layoutMap } from './layout'
import { ActivityMapSvg } from './map'
import {
  actionWord,
  failedResults,
  groupWork,
  previewReducer,
  type PreviewState,
  previewView,
  refusalText,
  skipReason,
} from './model'
import type { ActivitySummary, Preview, PreviewItem, PreviewRequest } from './types'
import { CountTile, MapDrawing } from './ui'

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

function stubActivity(item: PreviewItem, project: string | null): ActivitySummary {
  return {
    id: item.activity_id,
    kind: 'other',
    label: item.label ?? 'Activity',
    name: item.name,
    provider: '',
    project_id: project,
    parent_id: null,
    root_id: null,
    owner: null,
    management: 'managed',
    desired_state: 'running',
    observed_state: 'running',
    health: 'healthy',
    reason: null,
    capabilities: [],
    started_at: null,
    finished_at: null,
    cpu_percent: null,
    rss_bytes: null,
    ports: null,
    attention_count: 0,
    cp_rev: 0,
  }
}

/** The touched activities on a small map of their own, what the preview colours. */
export function blastActivities(preview: Preview, known: Map<string, ActivitySummary>): ActivitySummary[] {
  const items = [...preview.will_apply, ...preview.kept_shared, ...preview.impacted, ...preview.skipped]
  const seen = new Set<string>()
  const out: ActivitySummary[] = []
  for (const item of items) {
    if (seen.has(item.activity_id)) continue
    seen.add(item.activity_id)
    out.push(known.get(item.activity_id) ?? stubActivity(item, null))
  }
  return out
}

const ACTION_ICON = { stop: CircleStop, close: CircleStop, pause: Pause, resume: Play } as const

function ItemList({ title, items, note }: { title: string; items: PreviewItem[]; note: (item: PreviewItem) => string | null }) {
  if (items.length === 0) return null
  const shown = items.slice(0, 6)
  return (
    <div className="cp-ui-itemlist">
      <span className="iii-ui-eyebrow">{title}</span>
      <ul>
        {shown.map((item) => (
          <li key={item.activity_id}>
            <span>{item.name}</span>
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
  onClose,
  onOpenHistory,
  onOpenPolicies,
  onOpenAttention,
}: {
  request: PreviewRequest
  controls: PreviewControls
  known: Map<string, ActivitySummary>
  onClose: () => void
  onOpenHistory: () => void
  onOpenPolicies: () => void
  onOpenAttention: () => void
}) {
  const { state } = controls
  const { confirm: ask, dialog } = useConfirm()
  const preview = 'preview' in state ? state.preview : null
  const view = useMemo(() => (preview ? previewView(preview) : null), [preview])
  const layout = useMemo(
    () => (preview ? layoutMap(groupWork(blastActivities(preview, known), [], [])) : null),
    [preview, known],
  )
  const Icon = ACTION_ICON[request.action as keyof typeof ACTION_ICON] ?? Ban
  const word = actionWord(request.action)

  const toggleShared = async (next: boolean) => {
    if (!next) {
      controls.setIncludeShared(false)
      return
    }
    const agreed = await ask({
      title: 'Include shared work?',
      description: `${view?.counts.keep ?? 'Some'} activities are in use by other work. Stopping them can break what depends on them.`,
      confirmLabel: `Include and ${request.action}`,
      tone: 'danger',
    })
    if (agreed) controls.setIncludeShared(true)
  }

  const finished = state.phase === 'done'
  const counts = view?.counts
  return (
    <div className="cp-ui-pv" role="group" aria-label={`${word} ${request.title}`}>
      <header className="cp-ui-pv-h">
        <Icon size={16} />
        <h3>{`${word} ${request.title}`}</h3>
        {preview && (
          <Chip tone={preview.requires_approval ? 'warning' : 'neutral'}>
            {preview.requires_approval ? 'Needs your approval' : 'Approval not needed'}
          </Chip>
        )}
      </header>

      {state.phase === 'loading' && (
        <div className="cp-ui-pv-b" role="status" aria-label="Working out what this affects">
          <div className="cp-ui-pv-map is-working">
            <MapDrawing kind="assembling" />
            <p>Working out what this affects…</p>
          </div>
          <div className="cp-ui-cts">
            {[0, 1, 2, 3].map((i) => (
              <Skeleton key={i} className="cp-ui-sk is-tile" />
            ))}
          </div>
          <footer className="cp-ui-pv-f">
            <span className="cp-ui-sp" />
            <Button variant="secondary" onClick={onClose}>
              Cancel
            </Button>
            <Button variant="destructive" disabled>
              {word}
            </Button>
          </footer>
        </div>
      )}

      {state.phase === 'refused' && (
        <div className="cp-ui-pv-b">
          {(() => {
            const text = refusalText(state.code, state.message)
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
            <Button variant="secondary" onClick={onClose}>
              Close
            </Button>
          </footer>
        </div>
      )}

      {preview && view && layout && counts && (state.phase === 'ready' || state.phase === 'running' || state.phase === 'done') && (
        <div className="cp-ui-pv-b">
          <div className={`cp-ui-pv-map ${finished ? 'is-done' : ''}`}>
            {layout.nodes.length > 0 ? (
              <ActivityMapSvg
                layout={layout}
                label={`What ${request.action} would touch`}
                selectedId={null}
                blast={view.classes}
                scale={0.9}
              />
            ) : (
              <p className="cp-ui-meta">Nothing to show on the map.</p>
            )}
          </div>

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
                  headline={`${actionWord(request.action)}${request.action === 'stop' ? 'ped' : 'd'} ${counts.stop}`}
                  detail={counts.keep > 0 ? `${counts.keep} kept, still used by other work.` : undefined}
                  action={
                    <Button size="sm" variant="secondary" onClick={onOpenHistory}>
                      Open History
                    </Button>
                  }
                />
              )}
              {(state.outcome === 'partial' || state.outcome === 'failed') && (
                <StatusPanel
                  variant="alert"
                  role="alert"
                  headline={`${failedResults(state.command).length || counts.stop} didn't ${request.action}`}
                  detail={failedResults(state.command)
                    .slice(0, 3)
                    .map((f) => `${preview.will_apply.find((i) => i.activity_id === f.activity_id)?.name ?? 'An activity'}: ${f.reason}`)
                    .join(' ')}
                />
              )}
              {state.outcome === 'awaiting_approval' && (
                <StatusPanel
                  variant="info"
                  role="status"
                  headline="Waiting for your approval"
                  detail="Nothing changes until you approve it in Attention."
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
            <StatusPanel variant="info" headline={`Nothing to ${request.action}`} detail="Everything in this selection is finished or not managed by iii." />
          ) : null}

          <div className="cp-ui-cts" role="group" aria-label="What this does">
            <CountTile tone="stop" icon={<Icon size={16} />} n={counts.stop} delta={state.phase === 'ready' ? state.changed?.stop : undefined} word="Will stop" hint={view.memoryBytes != null ? `${formatBytes(view.memoryBytes)} in use` : undefined} />
            <CountTile tone="keep" icon={<Link size={16} />} n={counts.keep} delta={state.phase === 'ready' ? state.changed?.keep : undefined} word="Kept" hint="Used by other work" />
            <CountTile tone="aff" icon={<TriangleAlert size={16} />} n={counts.aff} delta={state.phase === 'ready' ? state.changed?.aff : undefined} word="Affected" hint="Loses its target" />
            <CountTile tone="skip" icon={<Ban size={16} />} n={counts.skip} delta={state.phase === 'ready' ? state.changed?.skip : undefined} word="Skipped" hint="Can't do this" />
          </div>

          {!finished && (
            <div className="cp-ui-lists">
              <ItemList title="Will stop" items={preview.will_apply} note={(i) => i.label ?? null} />
              <ItemList title="Kept" items={preview.kept_shared} note={(i) => (i.used_by?.length ? `used by ${i.used_by.length}` : null)} />
              <ItemList title="Affected" items={preview.impacted} note={() => 'loses its target'} />
              <ItemList title="Skipped" items={preview.skipped} note={(i) => skipReason(i.why)} />
            </div>
          )}

          <footer className="cp-ui-pv-f">
            {!finished && view.hasShared && (
              <Checkbox
                label="Include shared work"
                checked={controls.includeShared}
                disabled={state.phase === 'running'}
                onChange={(event) => void toggleShared(event.currentTarget.checked)}
              />
            )}
            {finished && state.outcome !== 'completed' && counts.stop > 0 && state.outcome !== 'awaiting_approval' && (
              <span className="cp-ui-meta">{`${counts.keep} kept`}</span>
            )}
            <span className="cp-ui-sp" />
            <Button variant="secondary" onClick={onClose} disabled={state.phase === 'running'}>
              {finished ? 'Close' : 'Cancel'}
            </Button>
            {finished && (state.outcome === 'partial' || state.outcome === 'failed') && (
              <Button variant="primary" onClick={controls.again}>
                Retry the rest
              </Button>
            )}
            {!finished && (
              <Button
                variant={request.action === 'stop' || request.action === 'close' ? 'destructive' : 'primary'}
                disabled={state.phase === 'running' || view.nothingToDo}
                onClick={controls.confirm}
              >
                {state.phase === 'running' ? 'Working…' : `${word} ${counts.stop}`}
              </Button>
            )}
          </footer>
        </div>
      )}
      {dialog}
    </div>
  )
}

/** Where a preview lives: a dialog, a bottom sheet on a phone. Closing it clears the request. */
export function PreviewHost({
  host,
  request,
  known,
  onClose,
  onSettled,
  onOpenHistory,
  onOpenPolicies,
  onOpenAttention,
}: {
  host: Host
  request: PreviewRequest | null
  known: Map<string, ActivitySummary>
  onClose: () => void
  onSettled: () => void
  onOpenHistory: () => void
  onOpenPolicies: () => void
  onOpenAttention: () => void
}) {
  const controls = usePreview(host, request, onSettled)
  const phone = useIsPhone()
  if (!request) return null
  const body = (
    <PreviewPanel
      request={request}
      controls={controls}
      known={known}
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
  if (phone) {
    return (
      <BottomSheet open onOpenChange={(open) => !open && onClose()}>
        <BottomSheetContent>
          <BottomSheetTitle className="cp-ui-vh">{`${actionWord(request.action)} ${request.title}`}</BottomSheetTitle>
          <BottomSheetDescription className="cp-ui-vh">Nothing changes until you confirm.</BottomSheetDescription>
          <div className="cp-ui-sheet-pad">{body}</div>
        </BottomSheetContent>
      </BottomSheet>
    )
  }
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="cp-ui-pv-dialog">
        <DialogTitle className="cp-ui-vh">{`${actionWord(request.action)} ${request.title}`}</DialogTitle>
        <DialogDescription className="cp-ui-vh">Nothing changes until you confirm.</DialogDescription>
        {body}
      </DialogContent>
    </Dialog>
  )
}
