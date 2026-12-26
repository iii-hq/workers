/** One line, in the row (review 2.3): the question where the click was, and what came of it. */

import { type Host, IconButton } from '@iii-dev/console-ui'
import { Check, LoaderCircle, Play, X } from '@iii-workers/icons'
import { type KeyboardEvent, type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { doneWords, type Found, foundFor, lineNote, lineTitle, type Mark, marksFor, placeFor, stopsWork } from './confirm'
import { Button } from './held'
import { ACTION_ICON } from './kinds'
import { actionWord, failedResults, nothingToDoText, previewView, sentence } from './model'
import { refusalCopy } from './model-detail'
import { isOutside, stopFailure, stopNote } from './model-outside'
import { nameIn, rowKindIn } from './model-work'
import { type PreviewControls, type Settled, usePreview } from './preview'
import type { ActivitySummary, PreviewRequest } from './types'

function InlineConfirm({
  action,
  said,
  name,
  title,
  note,
  outside,
  controls,
  phone,
  onClose,
  onOpenPolicies,
  onOpenAttention,
}: {
  action: string
  /** The person's word for the action. */
  said: string
  /** What it is about. */
  name: string
  /** "Pause Image optimization?" */
  title: string
  /** What happens, in a few words. */
  note: string
  /** What it is about, when iii did not start it: a stop that fails says why and how to do it by hand. */
  outside: { copyCommand: (() => void) | null } | null
  controls: PreviewControls
  phone: boolean
  onClose: () => void
  onOpenPolicies: () => void
  onOpenAttention: () => void
}) {
  const { state } = controls
  const box = useRef<HTMLDivElement | null>(null)
  useEffect(() => box.current?.focus(), [])
  const onKeyDown = (e: KeyboardEvent) => {
    e.stopPropagation()
    if (e.key === 'Escape' && state.phase !== 'running') onClose()
  }
  const stops = stopsWork(action)
  const Icon = ACTION_ICON[action] ?? Play
  const size = phone ? 'lg' : 'sm'
  const line = (tone: 'stop' | 'ask', headline: string, detail: string | null, buttons: ReactNode, icon = <Icon size={16} />) => (
    <div ref={box} tabIndex={-1} role="group" aria-label={headline} className={`cp-one ${tone === 'stop' ? 'is-stop' : ''} ${phone ? 'is-narrow' : ''}`} onKeyDown={onKeyDown}>
      {icon}
      <b>{headline}</b>
      {detail && <span className="cp-one-note">{detail}</span>}
      <span className="cp-one-acts">{buttons}</span>
    </div>
  )
  const close = (
    <Button size={size} variant={phone ? 'secondary' : 'ghost'} onClick={onClose}>
      Close
    </Button>
  )
  if (state.phase === 'refused') {
    const text = refusalCopy(state.code, state.message, action, 'item')
    return line(
      'stop',
      text.headline,
      text.detail,
      <>
        {close}
        {text.next === 'again' && (
          <Button acts size={size} variant="secondary" onClick={controls.again}>
            Ask again
          </Button>
        )}
        {text.next === 'policies' && (
          <Button size={size} variant="secondary" onClick={onOpenPolicies}>
            Open Policies
          </Button>
        )}
      </>,
    )
  }
  if (state.phase === 'done' && state.outcome === 'awaiting_approval')
    return line(
      'ask',
      'Waits for your approval',
      'A policy asks for it before this happens.',
      <>
        {close}
        <Button size={size} variant="secondary" onClick={onOpenAttention}>
          Open Attention
        </Button>
      </>,
    )
  if (state.phase === 'done' && (state.outcome === 'failed' || state.outcome === 'partial') && outside && stops) {
    const failed = failedResults(state.command)[0]
    const text = stopFailure(name, failed ? `${failed.code} ${failed.reason}` : state.command.status)
    return line(
      'stop',
      text.headline,
      text.detail,
      <>
        {close}
        {outside.copyCommand && (
          <Button size={size} variant="secondary" onClick={outside.copyCommand}>
            Copy command
          </Button>
        )}
      </>,
    )
  }
  if (state.phase === 'done' && (state.outcome === 'failed' || state.outcome === 'partial')) {
    const failed = failedResults(state.command, action)[0]
    return line(
      'stop',
      `${name || 'It'} didn't ${action === 'run' ? 'start' : said}`,
      failed ? sentence(failed.reason) : 'It did not answer. Nothing changed.',
      <>
        {close}
        <Button acts size={size} variant="secondary" onClick={controls.again}>
          Try again
        </Button>
      </>,
    )
  }
  if (state.phase === 'ready' && state.preview.will_apply.length === 0) {
    const text = nothingToDoText(action, previewView(state.preview))
    return line('ask', text.headline, text.detail, close)
  }
  const busy = state.phase === 'running' || state.phase === 'done'
  return line(
    stops ? 'stop' : 'ask',
    title,
    state.phase === 'ready' && state.changed ? 'It changed since you opened it. Check it again.' : note,
    <>
      <Button size={size} variant={phone ? 'secondary' : 'ghost'} onClick={onClose} disabled={busy}>
        Cancel
      </Button>
      <Button acts size={size} variant={stops ? 'destructive' : 'primary'} onClick={controls.confirm} disabled={state.phase !== 'ready'}>
        {busy && <LoaderCircle size={16} className="iii-ui-spin" />}
        {actionWord(said)}
      </Button>
    </>,
  )
}

/** The command that ends it by hand, for what this user of the machine cannot stop from here. */
async function copyKill(host: Host, id: string) {
  const { activity } = await host.iii.call<{ activity: { process?: { pid?: number | null } | null } }>('control-plane::activities::get', { activity_id: id })
  if (activity.process?.pid != null) await navigator.clipboard?.writeText(`kill ${activity.process.pid}`)
}

/** "Stopped 4 · New checkout lost :3000", in green, until it is dismissed. */
export function DoneLine({ headline, detail, onOpenHistory, onClose }: { headline: string; detail: string | null; onOpenHistory?: () => void; onClose: () => void }) {
  return (
    <div className="cp-one is-done" role="status">
      <Check size={16} />
      <b>{headline}</b>
      {detail && <span className="cp-one-note">{detail}</span>}
      <span className="cp-one-acts">
        {onOpenHistory && (
          <Button size="sm" variant="ghost" onClick={onOpenHistory}>
            Open History
          </Button>
        )}
        <IconButton label="Dismiss" size="sm" variant="ghost" onClick={onClose}>
          <X size={16} />
        </IconButton>
      </span>
    </div>
  )
}

export interface Question {
  request: PreviewRequest | null
  ask: (request: PreviewRequest | null) => void
  controls: PreviewControls
  found: Found
  known: ReadonlyMap<string, ActivitySummary>
  /** The panel is what shows it. */
  panel: boolean
  marks: Map<string, Mark> | null
  /** The question in one line, for the place the click came from. */
  line: ReactNode | null
  /** What came of the last stop, until it is dismissed. */
  done: ReactNode | null
  /** The same, when it was asked in the machine strip: it says so there. */
  stopped: { id: string | null; headline: string; clear: () => void } | null
  /** The name of what a stop asked in the strip is ending now. */
  stopping: string | null
}

const NONE: Found = { stop: [], checking: [] }

/** One question at a time: where it shows, what the tree marks meanwhile, and what came of it. */
export function useQuestion({
  host,
  active,
  unused,
  phone,
  onSettled,
  onOpenHistory,
  onOpenPolicies,
  onOpenAttention,
}: {
  host: Host
  active: readonly ActivitySummary[]
  /** What nothing uses any more, for "Review unused". */
  unused: ReadonlySet<string>
  phone: boolean
  onSettled: Settled
  onOpenHistory: () => void
  onOpenPolicies: () => void
  onOpenAttention: () => void
}): Question {
  const [request, setRequest] = useState<PreviewRequest | null>(null)
  const [done, setDone] = useState<{ headline: string; detail: string | null; id: string | null; strip: boolean } | null>(null)
  const controls = usePreview(host, request, onSettled)
  const { state } = controls
  const byId = useMemo(() => {
    const all = new Map(active.map((a) => [a.id, a]))
    const asked = request?.target.activity_id ? all.get(request.target.activity_id) : undefined
    // A schedule is called what its row calls it: its activity may only have the expression.
    if (request && asked && rowKindIn(asked, all) === 'schedule') all.set(asked.id, { ...asked, name: request.title })
    return all
  }, [active, request])
  // What was found is fixed at the click: the tree keeps moving under the question.
  // biome-ignore lint/correctness/useExhaustiveDependencies: read once, when it is asked
  const found = useMemo(() => (request ? foundFor(request, active, unused) : NONE), [request])
  const place = request ? placeFor(request, state, found) : null
  const marks = useMemo(() => (request && place === 'panel' ? marksFor(request, state, found, byId) : null), [request, place, state, found, byId])

  const ask = useCallback((next: PreviewRequest | null) => {
    if (next) setDone(null)
    setRequest(next)
  }, [])

  // One line that went well is over: the row says its new state, and a stop, whose row leaves, says it apart.
  useEffect(() => {
    if (!request || place !== 'line' || state.phase !== 'done' || (state.outcome !== 'completed' && state.outcome !== 'working')) return
    if (stopsWork(request.action) && state.outcome === 'completed') setDone({ ...doneWords(request.as ?? request.action, state.preview, byId), id: request.target.activity_id ?? null, strip: request.from === 'strip' })
    setRequest(null)
  }, [request, place, state, byId])

  const target = request?.target.activity_id ? byId.get(request.target.activity_id) : undefined
  const name = target ? nameIn(target, byId) : (request?.title ?? '')
  const clear = useCallback(() => setDone(null), [])
  const inside = 'preview' in state && state.preview ? state.preview.will_apply.length - 1 : 0
  return {
    request,
    ask,
    controls,
    found,
    known: byId,
    panel: place === 'panel',
    marks,
    line:
      request && place === 'line' ? (
        <InlineConfirm
          key={`${request.action}:${request.target.activity_id}`}
          action={request.action}
          said={request.as ?? request.action}
          name={name}
          title={lineTitle(request.as ?? request.action, name)}
          note={request.note ?? (target && isOutside(target) && stopsWork(request.action) ? stopNote(target) : lineNote(request.action, target ? rowKindIn(target, byId) : 'other', inside))}
          outside={target && isOutside(target) ? { copyCommand: target.kind === 'container' ? null : () => void copyKill(host, target.id).catch(() => undefined) } : null}
          controls={controls}
          phone={phone}
          onClose={() => setRequest(null)}
          onOpenPolicies={onOpenPolicies}
          onOpenAttention={onOpenAttention}
        />
      ) : null,
    done: done && !done.strip ? <DoneLine headline={done.headline} detail={done.detail} onOpenHistory={onOpenHistory} onClose={clear} /> : null,
    stopped: useMemo(() => (done?.strip ? { id: done.id, headline: done.headline, clear } : null), [done, clear]),
    stopping: request?.from === 'strip' && place === 'line' && state.phase === 'running' ? name : null,
  }
}
