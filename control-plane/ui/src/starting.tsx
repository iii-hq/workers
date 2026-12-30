/**
 * The machine starting, and what is old (review 2.7): the steps over the last picture the page kept, and the picture
 * itself, greyed, with the time it is from.
 */

import { Steps, StepTile } from '@iii-dev/native-ui-web/parts'
import type { Host } from '@iii-dev/console-ui'
import { Activity, Check, History, LoaderCircle, Plug, Server } from '@iii-workers/icons'
import { type KeyboardEvent, type ReactNode, type SyntheticEvent, useCallback, useEffect, useRef, useState } from 'react'
import { asOf } from './first'
import { type Picture, rememberedOf, savePicture } from './picture'

/** The picture is kept at most this often. */
const KEEP_MS = 30_000
/** An answer that takes less than this is a page that opens, not a machine that starts. */
export const SLOW_MS = 1000

const ICONS = [Plug, Server, Activity]
const STEPS = [
  { title: 'Engine', state: 'done' as const },
  { title: 'Workers', state: 'done' as const },
  { title: 'What runs', detail: 'reading', state: 'active' as const },
]

/** The last step of the start: the page is here, so the engine and its worker are. The Console draws the first two. */
export function StartSteps({ machine }: { machine: string | null }) {
  const name = machine ? `Starting ${machine}` : 'Starting'
  return (
    <section className="cp-go nui-root" role="status" aria-label={name}>
      <h2 className="cp-go-h">
        <LoaderCircle size={16} className="iii-ui-spin" aria-hidden="true" />
        {name}
      </h2>
      <Steps
        axis="horizontal"
        reached
        steps={STEPS}
        marker={(step, i) => {
          const Icon = ICONS[i] ?? Check
          return <StepTile state={step.state} icon={<Icon size={20} />} />
        }}
      />
    </section>
  )
}

function swallow(event: SyntheticEvent) {
  event.preventDefault()
  event.stopPropagation()
}

/**
 * What the page shows, as it was at `at`: still there to read, and nothing in it answers a click or a key until it is
 * now again. The same element either way, so what the person had open stays open. `note` is said over it otherwise.
 */
export function Shown({ at, note, children }: { at: number | null; note?: ReactNode; children: ReactNode }) {
  const old = at != null
  return (
    <div className={`cp-shown ${old ? 'is-old' : ''}`}>
      {old && (
        <div className="cp-shown-at">
          <span className="cp-asof">
            <History size={16} aria-hidden="true" />
            {asOf(at)}
          </span>
        </div>
      )}
      {!old && note}
      <div
        className="cp-shown-in"
        aria-disabled={old || undefined}
        onClickCapture={old ? swallow : undefined}
        onKeyDownCapture={old ? (e: KeyboardEvent) => e.key !== 'Tab' && !e.metaKey && !e.ctrlKey && swallow(e) : undefined}
      >
        {children}
      </div>
    </div>
  )
}

/** True once `waiting` has lasted `ms`. */
export function useLasting(waiting: boolean, ms: number): boolean {
  const [late, setLate] = useState(false)
  useEffect(() => {
    setLate(false)
    if (!waiting) return
    const timer = setTimeout(() => setLate(true), ms)
    return () => clearTimeout(timer)
  }, [waiting, ms])
  return late && waiting
}

/** Keeps the picture of a good read, `now`, for the page and for the Console: every 30 s at most, and on leaving the tab. */
export function useKeepPicture(host: Host, pageId: string, now: (() => Picture) | null, at: number | null) {
  const make = useRef(now)
  make.current = now
  const kept = useRef(0)
  const keep = useCallback(() => {
    const picture = make.current?.()
    if (!picture) return
    kept.current = Date.now()
    savePicture(picture)
    host.pages.remember?.(pageId, rememberedOf(picture))
  }, [host, pageId])
  const good = now != null
  // biome-ignore lint/correctness/useExhaustiveDependencies: each good read is a chance to keep it
  useEffect(() => {
    if (good && Date.now() - kept.current >= KEEP_MS) keep()
  }, [good, at, keep])
  useEffect(() => {
    const hidden = () => document.hidden && keep()
    document.addEventListener('visibilitychange', hidden)
    return () => document.removeEventListener('visibilitychange', hidden)
  }, [keep])
}
