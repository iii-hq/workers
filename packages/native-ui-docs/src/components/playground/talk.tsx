'use client'

import { Fragment, type ReactNode, useEffect, useRef, useState } from 'react'
import type { Draft, SessionState } from '@/playground/loop'
import { partialString } from '@/playground/names'
import type { Call, Result } from '@/playground/types'
import { castOf } from './cast'

const WORKER = (fn: string) => (fn.startsWith('docs') ? 'docs' : 'app')

/** The little Markdown a model writes in a sentence: bold and code. */
function Said({ text }: { text: string }) {
  const parts = text.split(/(\*\*[^*]+\*\*|`[^`]+`)/g)
  return (
    <p className="talk-said">
      {parts.map((p, i): ReactNode => {
        if (p.startsWith('**') && p.endsWith('**') && p.length > 4) return <b key={i}>{p.slice(2, -2)}</b>
        if (p.startsWith('`') && p.endsWith('`') && p.length > 2) return <code key={i}>{p.slice(1, -1)}</code>
        return <Fragment key={i}>{p}</Fragment>
      })}
    </p>
  )
}

const lines = (text: string) => text.split('\n').length
const many = (n: number, one: string) => `${n} ${one}${n === 1 ? '' : 's'}`

/** A call and what came of it. */
function CallCard({ call, result }: { call: Call; result: Result | undefined }) {
  const input = call.input as {
    title?: string
    source?: string
    names?: string[]
    edits?: { find: string; replace: string }[]
  }
  const edits = Array.isArray(input?.edits) ? input.edits : null
  const what = edits
    ? many(edits.length, 'change')
    : typeof input?.source === 'string'
      ? many(lines(input.source), 'line')
      : Array.isArray(input?.names)
        ? input.names.join(', ')
        : ''
  return (
    <details className={`call h-${castOf(WORKER(call.fn)).hue}`} data-failed={result?.failed || undefined}>
      <summary>
        <code>{call.fn}</code>
        <span>{what}</span>
        <b>
          {!result ? 'running' : result.failed ? 'it has a problem' : WORKER(call.fn) === 'docs' ? 'read' : 'it runs'}
        </b>
      </summary>
      {result?.failed ? <p className="call-problem">{result.text}</p> : null}
      <div className="call-more">
        {edits?.map((e, i) => (
          <pre key={i} className="call-edit">
            <del>{e.find}</del>
            <ins>{e.replace}</ins>
          </pre>
        ))}
        {result && !result.failed ? <pre>{result.text.slice(0, 4000)}</pre> : null}
      </div>
    </details>
  )
}

/** A reply while it arrives: its words, and the end of what it is writing into a call. */
function Arriving({ draft }: { draft: Draft }) {
  const nothing = !draft.text && !draft.thinking && !draft.calls.length
  return (
    <div className="talk-one">
      {draft.thinking && !draft.text && !draft.calls.length ? <p className="talk-thinking">{draft.thinking}</p> : null}
      {nothing ? <p className="talk-thinking">Thinking</p> : null}
      {draft.text ? <Said text={draft.text} /> : null}
      {draft.calls.map((c, i) => {
        const source = partialString(c.json, 'source')
        const n = source ? lines(source) : 0
        const tail = source === null ? (c.json.split('"replace":').at(-1) ?? '').slice(-220) : ''
        return (
          <div key={i} className={`call call-live h-${castOf(WORKER(c.fn)).hue}`}>
            <p className="call-head">
              <code>{c.fn}</code>
              <span>{source !== null ? many(n, 'line') : 'writing'}</span>
            </p>
            {tail ? <pre className="call-tail">{tail.replaceAll('\\n', '\n').replaceAll('\\"', '"')}</pre> : null}
          </div>
        )
      })}
    </div>
  )
}

/** Seconds until a busy provider is asked again. */
function Wait({ until, why }: { until: number; why: string }) {
  const [left, setLeft] = useState(() => Math.ceil((until - Date.now()) / 1000))
  useEffect(() => {
    const timer = setInterval(() => setLeft(Math.ceil((until - Date.now()) / 1000)), 250)
    return () => clearInterval(timer)
  }, [until])
  return (
    <p className="talk-wait">
      <b className="pixel">{Math.max(0, left)}</b>
      <span>
        {why} It asks again {left > 0 ? `in ${left} s` : 'now'}.
      </span>
    </p>
  )
}

export function Talk({
  session,
  onRetry,
  onKey,
  children,
}: {
  session: SessionState
  onRetry: () => void
  /** Another key, or another provider. */
  onKey: () => void
  children?: ReactNode
}) {
  const box = useRef<HTMLDivElement>(null)
  const stuck = useRef(true)
  const { entries, draft, problem, retryAt, status } = session
  // It follows what arrives, unless somebody scrolled up to read.
  // biome-ignore lint/correctness/useExhaustiveDependencies: every change of the session moves the end
  useEffect(() => {
    const el = box.current
    if (el && stuck.current) el.scrollTop = el.scrollHeight
  }, [session])
  const answers = new Map(
    entries.flatMap((e) => (e.role === 'function' ? e.results.map((r) => [r.id, r] as const) : [])),
  )
  return (
    <div
      ref={box}
      className="talk"
      onScroll={(e) => {
        const el = e.currentTarget
        stuck.current = el.scrollHeight - el.scrollTop - el.clientHeight < 60
      }}
    >
      {entries.map((e) => {
        if (e.role === 'function') return null
        if (e.role === 'user')
          return (
            <p key={e.id} className="talk-ask">
              {e.text}
            </p>
          )
        return (
          <div key={e.id} className="talk-one">
            {e.thinking ? (
              <details className="talk-thought">
                <summary>What it thought</summary>
                <p>{e.thinking}</p>
              </details>
            ) : null}
            {e.text ? <Said text={e.text} /> : null}
            {e.calls.map((c) => (
              <CallCard key={c.id} call={c} result={answers.get(c.id)} />
            ))}
          </div>
        )
      })}
      {draft ? <Arriving draft={draft} /> : null}
      {status === 'waiting' && retryAt ? <Wait until={retryAt} why={problem?.text ?? ''} /> : null}
      {status === 'stopped' ? <p className="talk-note">You stopped it here. What it wrote so far stays.</p> : null}
      {status === 'failed' && problem ? (
        <div className="talk-problem" role="alert">
          <p>{problem.text}</p>
          {problem.kind === 'steps' || problem.kind === 'refusal' ? null : (
            <button type="button" className="btn btn-main" onClick={onRetry}>
              Try again
            </button>
          )}
          {problem.kind === 'key' || problem.kind === 'credit' ? (
            <button type="button" className="btn btn-line" onClick={onKey}>
              Use another key
            </button>
          ) : null}
        </div>
      ) : null}
      {children}
    </div>
  )
}
