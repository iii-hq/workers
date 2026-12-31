'use client'

import { NativeUiPreview, WIDE_AT } from '@iii-dev/native-ui-web'
import { highlightLines } from '@iii-dev/native-ui-web/highlight'
import { AppWindow, Download, Monitor, Smartphone } from '@iii-workers/icons'
import { Fragment, useEffect, useMemo, useRef, useState } from 'react'
import { track } from '@/lib/analytics'
import { partialString } from '@/playground/names'
import { CopyButton } from '../copy-button'
import { Figure } from '../figure'
import type { Bench } from './use-playground'

const SIZES = [
  { id: 'phone', title: 'Phone', w: 390, icon: Smartphone },
  { id: 'tablet', title: 'Tablet', w: 780, icon: AppWindow },
  { id: 'computer', title: 'Computer', w: 1180, icon: Monitor },
] as const

function Code({ source, follow }: { source: string; follow?: boolean }) {
  const box = useRef<HTMLPreElement>(null)
  const lines = useMemo(() => highlightLines(source.replace(/\n$/, ''), 'tsx'), [source])
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new line moves the end
  useEffect(() => {
    if (follow && box.current) box.current.scrollTop = box.current.scrollHeight
  }, [source, follow])
  return (
    <pre ref={box} className="nui-root screen-code">
      <code>
        {lines.map((line, i) => (
          <Fragment key={i}>
            {i > 0 ? '\n' : null}
            <span className="code-line">
              {line.segments.map((s, j) =>
                s.kind ? (
                  <span key={j} className={`nui-c-${s.kind}`}>
                    {s.text}
                  </span>
                ) : (
                  s.text
                ),
              )}
            </span>
          </Fragment>
        ))}
      </code>
    </pre>
  )
}

/** The app in a window of `width`, drawn smaller when there is less room than that. */
function Stand({ bundle, width }: { bundle: string; width: number }) {
  const box = useRef<HTMLDivElement>(null)
  const [room, setRoom] = useState({ w: 0, h: 0 })
  useEffect(() => {
    const el = box.current
    if (!el) return
    const measure = () => setRoom({ w: el.clientWidth, h: el.clientHeight })
    measure()
    const ro = new ResizeObserver(measure)
    ro.observe(el)
    return () => ro.disconnect()
  }, [])
  const scale = Math.min(1, room.w / width)
  return (
    <div className="screen-room" ref={box}>
      {room.w ? (
        <div className="screen-window" style={{ width: width * scale, height: room.h }}>
          <div style={{ width, height: room.h / scale, transform: `scale(${scale})`, transformOrigin: '0 0' }}>
            {/* No `ownPages`: a model wrote this app, not the site. */}
            <NativeUiPreview
              bundle={bundle}
              ns="demo"
              windowClass={width >= WIDE_AT ? 'wide' : 'compact'}
              style={{ height: '100%' }}
            />
          </div>
        </div>
      ) : null}
    </div>
  )
}

/** What there is to look at: the code while the first draft is written, then the app, in any of its versions. */
export function Screen({ bench, onShow }: { bench: Bench; onShow: (n: number) => void }) {
  const { session, versions, shown } = bench
  const [tab, setTab] = useState<'app' | 'code'>('app')
  const [size, setSize] = useState<number | null>(null)
  const box = useRef<HTMLElement>(null)
  // The first size is the widest that fits.
  useEffect(() => {
    if (box.current) setSize((s) => s ?? ((box.current?.clientWidth ?? 0) > 760 ? 780 : 390))
  }, [])
  const version = versions[shown - 1] ?? null
  const writing = session.draft?.calls.map((c) => partialString(c.json, 'source')).findLast((s) => s !== null) ?? null
  // Before there is an app: what is being written, or the last whole draft.
  const last = session.entries
    .flatMap((e) => (e.role === 'assistant' ? e.calls : []))
    .findLast((c) => c.fn === 'app::write')
  const draft = writing ?? (last?.input as { source?: string } | undefined)?.source ?? null
  const code = tab === 'code' ? (writing ?? version?.source ?? draft) : version ? null : draft
  const busy = session.status === 'running' || session.status === 'waiting'
  const save = () => {
    if (!version) return
    const url = URL.createObjectURL(new Blob([version.source], { type: 'text/plain' }))
    const a = Object.assign(document.createElement('a'), { href: url, download: 'app.tsx' })
    a.click()
    track('code_copied', { what: 'app', how: 'save' })
    setTimeout(() => URL.revokeObjectURL(url), 5000)
  }
  return (
    <section className="screen h-green" ref={box} aria-label="The app">
      <div className="screen-tools">
        {/* biome-ignore lint/a11y/useSemanticElements: a row of buttons, not a part of a form */}
        <div className="switcher" role="group" aria-label="Look at">
          <button type="button" aria-pressed={tab === 'app'} onClick={() => setTab('app')}>
            App
          </button>
          <button type="button" aria-pressed={tab === 'code'} onClick={() => setTab('code')}>
            Code
          </button>
        </div>
        {tab === 'app' && version ? (
          // biome-ignore lint/a11y/useSemanticElements: a row of buttons, not a part of a form
          <div className="switcher switcher-sizes" role="group" aria-label="Window">
            {SIZES.map((s) => {
              const Icon = s.icon
              return (
                <button
                  key={s.id}
                  type="button"
                  aria-label={s.title}
                  title={s.title}
                  aria-pressed={size === s.w}
                  onClick={() => setSize(s.w)}
                >
                  <Icon size={18} aria-hidden />
                </button>
              )
            })}
          </div>
        ) : null}
        {versions.length > 1 ? (
          // biome-ignore lint/a11y/useSemanticElements: a row of buttons, not a part of a form
          <div className="switcher" role="group" aria-label="Version">
            {versions.map((v) => (
              <button key={v.n} type="button" aria-pressed={v.n === shown} onClick={() => onShow(v.n)}>
                {v.n}
              </button>
            ))}
          </div>
        ) : null}
        {version ? (
          <span className="screen-take">
            <CopyButton key={version.n} text={version.source} what="app" />
            <button type="button" className="copy-button" aria-label="Save app.tsx" title="Save app.tsx" onClick={save}>
              <Download size={14} aria-hidden />
            </button>
          </span>
        ) : null}
      </div>
      {code !== null ? (
        <Code source={code} follow={writing !== null} />
      ) : version && size ? (
        <Stand bundle={version.checked.bundle ?? ''} width={size} />
      ) : (
        <div className="screen-none">
          <Figure className="screen-fig" asleep={!busy} />
          <Figure className="screen-fig" asleep={!busy} delay={0.7} />
          <Figure className="screen-fig" asleep={!busy} delay={1.6} />
        </div>
      )}
      {bench.trouble && busy ? <p className="screen-trouble">{bench.trouble.split('\n')[0]}</p> : null}
    </section>
  )
}
