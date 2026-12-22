/**
 * What a stop, or an action on many things, would touch (review 2.3). It opens at once with what the loaded tree
 * already says; the control plane's preview replaces it, and only that one can be confirmed. Beside the tree on a
 * wide pane, a sheet on a phone, a dialog elsewhere. The one-line question lives in `confirm.tsx`.
 */

import {
  BottomSheet,
  BottomSheetContent,
  BottomSheetDescription,
  BottomSheetTitle,
  Checkbox,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  type Host,
  IconButton,
  StatusPanel,
  useConfirm,
} from '@iii-dev/console-ui'
import { Meter } from '@iii-dev/native-ui-web/parts'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { Ban, LoaderCircle, TriangleAlert, X } from '@iii-workers/icons'
import { useCallback, useEffect, useMemo, useReducer, useRef, useState } from 'react'
import { executePreview, isStale, requestPreview } from './api'
import { doneWords, extentOf, type Found, type Group, groupsFor, stopsWork } from './confirm'
import { Button } from './held'
import { ACTION_ICON, KIND_ICON } from './kinds'
import { useIsPhone } from './media'
import { actionWord, type Asked, askedReducer, failedResults, kindWord, nothingToDoText, type PreviewEvent, type PreviewState, previewView } from './model'
import { bulkNote, confirmLabel, isDestructive, previewHeadline, progressive, refusalCopy, sharedNote } from './model-detail'
import { nameIn, rowKindIn } from './model-work'
import type { ActivitySummary, Command, PreviewRequest, ProjectRow } from './types'

export interface PreviewControls {
  state: PreviewState
  includeShared: boolean
  setIncludeShared: (next: boolean) => void
  confirm: () => void
  again: () => void
}

const LOADING: PreviewState = { phase: 'loading' }

/** Runs one preview and its confirmation; settles through `onSettled` when the command changed something. */
export function usePreview(host: Host, request: PreviewRequest | null, onSettled: () => void): PreviewControls {
  const [asked, dispatch] = useReducer(askedReducer<PreviewRequest>, { of: null, state: LOADING } as Asked<PreviewRequest>)
  const [sharedFor, setSharedFor] = useState<PreviewRequest | null>(null)
  // A new request draws once before its preview is asked: until then it is loading, never what the last one ended as.
  const state = asked.of === request ? asked.state : LOADING
  const includeShared = request != null && sharedFor === request
  const [round, setRound] = useState(0)
  const key = useRef<string>('')
  const generation = useRef(0)

  // biome-ignore lint/correctness/useExhaustiveDependencies: a new request or round starts a new preview
  useEffect(() => {
    if (!request) return
    const mine = ++generation.current
    const say = (event: PreviewEvent) => mine === generation.current && dispatch({ of: request, event })
    say({ type: 'reset' })
    requestPreview(host.iii, request.action, request.target, includeShared)
      .then((preview) => say({ type: 'previewed', preview }))
      .catch((cause) => say({ type: 'refused', code: errorCode(cause) ?? 'failed', message: errorMessage(cause) }))
  }, [host, request, includeShared, round])

  useEffect(() => {
    if (!request) generation.current++
  }, [request])

  const confirm = useCallback(() => {
    if (!request || state.phase !== 'ready') return
    const preview = state.preview
    const say = (event: PreviewEvent) => dispatch({ of: request, plan: preview.preview_id, event })
    say({ type: 'confirm' })
    key.current = `${preview.preview_id}:${Date.now().toString(36)}`
    executePreview(host.iii, preview.preview_id, key.current)
      .then((answer) => {
        if (isStale(answer)) say({ type: 'stale', preview: answer.preview })
        else {
          say({ type: 'executed', command: answer as Command })
          onSettled()
        }
      })
      .catch((cause) => say({ type: 'refused', code: errorCode(cause) ?? 'failed', message: errorMessage(cause) }))
  }, [host, request, state, onSettled])

  const setIncludeShared = (next: boolean) => setSharedFor(next ? request : null)
  return { state, includeShared, setIncludeShared, confirm, again: () => setRound((r) => r + 1) }
}

/** A coloured block per thing: red stops, amber loses something. The hatched one moves while it is still checking. */
const EXTENT: Record<Group['effect'], string> = { stop: 'var(--color-alert)', aff: 'var(--color-warn)', keep: 'var(--color-ink-disabled)', skip: 'var(--color-ink-disabled)' }

/** What is still being checked is the bar's empty end, which moves. */
function ExtentBar({ groups, checking }: { groups: readonly Pick<Group, 'effect' | 'n'>[]; checking: boolean }) {
  const blocks = extentOf(groups).map((b) => ({ value: b.weight, color: EXTENT[b.effect] }))
  return (
    <div className={`nui-root cp-ext ${checking ? 'is-checking' : ''}`} aria-hidden="true">
      <Meter segments={blocks} thickness={14} max={checking ? blocks.reduce((n, b) => n + b.value, 2) : null} />
    </div>
  )
}

const SHOWN = 6

function GroupList({ effect, n, word, port, items, children }: Omit<Group, 'key'> & { children?: React.ReactNode }) {
  const [all, setAll] = useState(false)
  const shown = all ? items : items.slice(0, SHOWN)
  return (
    <section className={`cp-grp is-${effect}`} aria-label={`${n} ${word}${port != null ? ` :${port}` : ''}`}>
      <div className="cp-grp-n">
        <b>{n}</b>
        {word}
        {port != null && <span className="cp-ui-mono">:{port}</span>}
        {children}
      </div>
      <ul>
        {shown.map((i) => {
          const Icon = KIND_ICON[i.kind]
          return (
            <li key={i.id}>
              <span className="cp-grp-i" aria-hidden="true">
                <Icon size={16} />
              </span>
              <b className="cp-ui-trunc">{i.name}</b>
              <span className={`cp-ui-faint ${i.port != null ? 'cp-ui-mono' : ''}`}>{i.port != null ? `:${i.port}` : i.note}</span>
            </li>
          )
        })}
      </ul>
      {items.length > shown.length && (
        <Button size="sm" variant="ghost" onClick={() => setAll(true)}>
          {`${items.length - shown.length} more`}
        </Button>
      )}
    </section>
  )
}

export function PreviewPanel({
  request,
  controls,
  found,
  known,
  projects,
  onClose,
  onOpenHistory,
  onOpenPolicies,
  onOpenAttention,
  own = true,
}: {
  request: PreviewRequest
  controls: PreviewControls
  /** What the tree says while the preview is on its way. */
  found: Found
  known: ReadonlyMap<string, ActivitySummary>
  projects: readonly ProjectRow[]
  onClose: () => void
  onOpenHistory: () => void
  onOpenPolicies: () => void
  onOpenAttention: () => void
  /** It closes itself; in a sheet or a dialog, they do. */
  own?: boolean
}) {
  const { state } = controls
  const { confirm: ask, dialog } = useConfirm()
  const preview = 'preview' in state ? state.preview : null
  const view = useMemo(() => (preview ? previewView(preview) : null), [preview])
  const projectName = useCallback((id: string | null) => projects.find((p) => p.id === id)?.name ?? null, [projects])
  const loading = state.phase === 'loading'
  const groups = useMemo((): Group[] => {
    if (preview) return groupsFor(preview, request.action, known, projectName)
    const items = found.stop.map((a) => ({ id: a.id, name: nameIn(a, known), kind: rowKindIn(a, known), note: null, port: a.ports?.[0] ?? null }))
    return items.length > 0 ? [{ key: 'found', effect: 'stop', n: items.length, word: 'found, checking what uses them', port: null, items }] : []
  }, [preview, request.action, known, projectName, found.stop])
  const target = request.target.activity_id ? known.get(request.target.activity_id) : undefined
  const Icon = ACTION_ICON[request.action] ?? Ban
  const destructive = isDestructive(request.action)
  const headline = previewHeadline(request.action, request.target, target ? nameIn(target, known) : request.title)
  const note = bulkNote(request.target)
  const finished = state.phase === 'done'
  const busy = state.phase === 'running'
  const n = preview?.will_apply.length ?? found.stop.length + found.checking.length

  const toggleShared = async (next: boolean) => {
    if (!next) return controls.setIncludeShared(false)
    const first = preview?.kept_shared[0]
    const agreed = await ask({
      title: 'Include shared work?',
      description: `${first ? `${first.name} is used by other work.` : 'Some work is used by other work.'} Stopping it breaks what depends on it.`,
      confirmLabel: `Include and ${request.action}`,
      tone: 'danger',
    })
    if (agreed) controls.setIncludeShared(true)
  }

  const refused = () => {
    if (state.phase !== 'refused') return null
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
            <Button acts size="sm" variant="secondary" onClick={controls.again}>
              Preview again
            </Button>
          ) : undefined
        }
      />
    )
  }

  const outcome = () => {
    if (state.phase !== 'done') return null
    const history = (
      <Button size="sm" variant="secondary" onClick={onOpenHistory}>
        Open History
      </Button>
    )
    if (state.outcome === 'completed') {
      const words = doneWords(request.action, state.preview, known)
      return <StatusPanel variant="success" role="status" headline={words.headline} detail={words.detail ?? 'Nothing else was using it.'} action={history} />
    }
    if (state.outcome === 'awaiting_approval')
      return (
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
      )
    if (state.outcome === 'working') return <StatusPanel variant="info" role="status" headline="Still working" detail="The result appears in History when it settles." />
    const failed = failedResults(state.command)
    const first = failed[0] && known.get(failed[0].activity_id)
    const did = Math.max(0, state.preview.will_apply.length - failed.length)
    return (
      <StatusPanel
        variant="warn"
        role="alert"
        headline={`${doneWords(request.action, { ...state.preview, will_apply: [] }, known).headline.replace(/ 0$/, '')} ${did} · ${failed.length || state.preview.will_apply.length} didn't ${request.action}`}
        detail={first ? `${nameIn(first, known)}: ${failed[0]?.reason}` : failed.map((f) => f.reason).join(' ')}
        action={history}
      />
    )
  }

  return (
    <div className={`cp-det ${own ? '' : 'is-in'}`} role="group" aria-label={headline}>
      <header className="cp-det-h">
        <span className={`cp-det-i ${stopsWork(request.action) ? 'is-stop' : ''}`} aria-hidden="true">
          <Icon size={16} />
        </span>
        <h3>{headline}</h3>
        {own && (
          <IconButton label="Close" size="sm" variant="ghost" onClick={onClose} disabled={busy}>
            <X size={16} />
          </IconButton>
        )}
      </header>
      <div className="cp-det-b" aria-live="polite">
        {refused()}
        {outcome()}
        {state.phase === 'ready' && state.changed && (
          <StatusPanel variant="warn" icon={<TriangleAlert size={16} />} headline="Changed since you opened it" detail="This is the new preview. Check it before you confirm." />
        )}
        {!finished && state.phase !== 'refused' && (
          <>
            {note && <p className="cp-ui-desc">{note}</p>}
            {(loading || groups.some((g) => g.effect !== 'skip')) && <ExtentBar groups={groups} checking={loading} />}
            {loading && groups.length === 0 && (
              <p className="cp-ui-meta" role="status">
                Checking what this touches…
              </p>
            )}
            {!loading && view?.nothingToDo && <StatusPanel variant="info" {...nothingToDoText(request.action, view)} />}
            {groups.map(({ key, ...g }) => (
              <GroupList key={key} {...g} />
            ))}
            {view?.hasShared && (
              <div className="cp-ui-pv-shared">
                <Checkbox label="Include shared work" checked={controls.includeShared} disabled={busy} onChange={(event) => void toggleShared(event.currentTarget.checked)} />
                <span className="cp-ui-meta">{sharedNote(preview?.kept_shared ?? [], request.action)}</span>
              </div>
            )}
          </>
        )}
      </div>
      <footer className="cp-det-f">
        <Button variant="ghost" onClick={onClose} disabled={busy}>
          {finished || state.phase === 'refused' ? 'Close' : 'Cancel'}
        </Button>
        <span className="cp-ui-sp" />
        {finished && (state.outcome === 'partial' || state.outcome === 'failed') && (
          <Button acts variant="primary" onClick={controls.again}>
            Try again
          </Button>
        )}
        {!finished && state.phase !== 'refused' && (
          <Button acts variant={destructive ? 'destructive' : 'primary'} disabled={state.phase !== 'ready' || view?.nothingToDo} onClick={controls.confirm}>
            {loading || busy ? <LoaderCircle size={16} className="iii-ui-spin" /> : <Icon size={16} />}
            {busy ? progressive(request.action, n) : n > 0 ? confirmLabel(request.action, n) : actionWord(request.action)}
          </Button>
        )}
      </footer>
      {dialog}
    </div>
  )
}

const NOTHING_FOUND: Found = { stop: [], checking: [] }

/** Where the panel lives: `inline`, an aside beside the tree; else a dialog, a bottom sheet on a phone. */
export function PreviewHost({
  request,
  controls,
  found = NOTHING_FOUND,
  known,
  projects,
  onClose,
  onOpenHistory,
  onOpenPolicies,
  onOpenAttention,
  placement = 'dialog',
}: {
  request: PreviewRequest | null
  controls: PreviewControls
  found?: Found
  known: ReadonlyMap<string, ActivitySummary>
  projects: readonly ProjectRow[]
  onClose: () => void
  onOpenHistory: () => void
  onOpenPolicies: () => void
  onOpenAttention: () => void
  placement?: 'dialog' | 'inline'
}) {
  const phone = useIsPhone()
  if (!request) return null
  const leave = (go: () => void) => () => {
    onClose()
    go()
  }
  const body = (
    <PreviewPanel
      request={request}
      controls={controls}
      found={found}
      known={known}
      projects={projects}
      onClose={onClose}
      onOpenHistory={leave(onOpenHistory)}
      onOpenPolicies={leave(onOpenPolicies)}
      onOpenAttention={leave(onOpenAttention)}
      own={placement === 'inline'}
    />
  )
  const title = previewHeadline(request.action, request.target, request.title)
  if (placement === 'inline') return <aside aria-label={title}>{body}</aside>
  if (phone) {
    return (
      <BottomSheet open onOpenChange={(open) => !open && onClose()}>
        <BottomSheetContent>
          <BottomSheetTitle className="cp-ui-vh">{title}</BottomSheetTitle>
          <BottomSheetDescription className="cp-ui-vh">Nothing changes until you confirm.</BottomSheetDescription>
          {body}
        </BottomSheetContent>
      </BottomSheet>
    )
  }
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="cp-det-dialog">
        <DialogTitle className="cp-ui-vh">{title}</DialogTitle>
        <DialogDescription className="cp-ui-vh">Nothing changes until you confirm.</DialogDescription>
        {body}
      </DialogContent>
    </Dialog>
  )
}
