'use client'

import { ArrowRight, ArrowUp, Square } from '@iii-workers/icons'
import { type ReactNode, useEffect, useRef, useState } from 'react'
import { track } from '@/lib/analytics'
import { IDEAS, ideaOf } from '@/lib/ideas'
import { count } from '@/playground/loop'
import { runFor } from '@/playground/runs'
import type { Effort } from '@/playground/types'
import { Figure } from '../figure'
import { Cast } from './cast'
import { Screen } from './screen'
import { SeatDialog, SeatDoors } from './seat'
import type { Door } from './seats'
import { Talk } from './talk'
import { type Seat, usePlayground, written } from './use-playground'

/** What is said to the agent while it works or after: it joins the turn, or starts the next one. */
function Say({
  busy,
  written,
  onSay,
  onStop,
}: {
  busy: boolean
  written: boolean
  onSay: (text: string) => void
  onStop: () => void
}) {
  const [text, setText] = useState('')
  const send = () => {
    if (!text.trim()) return
    onSay(text)
    setText('')
  }
  return (
    <form
      className="say"
      onSubmit={(e) => {
        e.preventDefault()
        send()
      }}
    >
      <textarea
        aria-label="Say something to the agent"
        placeholder={busy ? 'Say something while it works' : written ? 'Ask for a change' : 'What would you change?'}
        rows={2}
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={enter(send)}
      />
      {busy ? (
        <button type="button" className="say-go say-stop" aria-label="Stop" onClick={onStop}>
          <Square size={14} aria-hidden />
        </button>
      ) : null}
      <button type="submit" className="say-go" aria-label="Send" disabled={!text.trim()}>
        <ArrowUp size={18} aria-hidden />
      </button>
    </form>
  )
}

const enter = (go: () => void) => (e: React.KeyboardEvent) => {
  if (e.key !== 'Enter' || e.shiftKey || e.nativeEvent.isComposing) return
  e.preventDefault()
  go()
}

/** The page: what to build and who builds it, and then the bench, where it is built. */
export function Playground({ children }: { children: ReactNode }) {
  const { bench, start, say, stop, retry, use, show, clear } = usePlayground()
  const [ask, setAsk] = useState('')
  /** The provider with the visitor's key in it; null plays what was written in advance. */
  const [seat, setSeat] = useState<Seat | null>(null)
  const [door, setDoor] = useState<Door['id'] | null>(null)
  const [built, setBuilt] = useState<string | null>(null)
  const [need, setNeed] = useState<string | null>(null)
  const [choosing, setChoosing] = useState(false)
  const [view, setView] = useState<'talk' | 'screen'>('talk')
  const doors = useRef<HTMLElement>(null)
  const box = useRef<HTMLTextAreaElement>(null)
  /** Whose session is on the bench. */
  const theirs = useRef<Seat['provider'] | null>(null)

  useEffect(() => {
    const said = /^#ask=(.+)$/.exec(window.location.hash)?.[1]
    if (!said) return
    try {
      setAsk(decodeURIComponent(said))
    } catch {
      // Half an escape: somebody's own link.
    }
    history.replaceState(null, '', window.location.pathname)
  }, [])

  // On a phone one of the two is on the screen: the app takes its place when it first runs.
  const there = bench.versions.length > 0
  const by = seat?.provider.id ?? 'script'
  // biome-ignore lint/correctness/useExhaustiveDependencies: who sits down later did not write this one
  useEffect(() => {
    if (!there) return
    setView('screen')
    track('playground_app', { by })
  }, [there])

  const run = runFor(ask)
  const build = () => {
    const text = ask.trim()
    if (!text) return box.current?.focus()
    if (!seat && (door || !run)) {
      setNeed(
        door
          ? 'Connect your key first.'
          : 'Nobody wrote this one in advance. Pick who builds it, and it gets built for real.',
      )
      doors.current?.scrollIntoView({ block: 'center' })
      return
    }
    setNeed(null)
    setBuilt(text)
    setView('talk')
    window.scrollTo({ top: 0, behavior: 'instant' })
    theirs.current = seat?.provider ?? null
    track('playground_run', { by, idea: ideaOf(text) })
    start(seat ?? written(run as NonNullable<typeof run>), text)
  }
  const sit = (next: Seat | null) => {
    // The key is forgotten: whatever still runs on it ends.
    if (!next && seat && theirs.current === seat.provider) stop()
    setSeat(next)
    setNeed(null)
    if (next) setDoor(next.provider.id as Door['id'])
  }
  /** Goes on with who sits there now. Another provider can't read this session: it starts one, from the app so far. */
  const go = (text: string | null) => {
    if (text !== null) track('playground_change', { by })
    if (!seat || seat.provider === theirs.current) return text === null ? retry() : say(text)
    theirs.current = seat.provider
    const last = bench.session.entries.findLast((e) => e.role === 'user')
    start(seat, text ?? (last?.role === 'user' ? last.text : (built ?? '')), bench.versions[bench.shown - 1])
  }
  const model = (id: string, effort: Effort) => {
    if (!seat) return
    setSeat({ ...seat, model: id, effort })
    use(id, effort)
  }
  const seats = <SeatDoors open={door} onOpen={setDoor} seat={seat} onSeat={sit} onModel={model} />

  if (built === null)
    return (
      <>
        <section className="wish h-green" aria-labelledby="wish-title">
          <h1 id="wish-title" className="pixel wish-title">
            Say what you want to see
          </h1>
          <p className="wish-lead">
            An agent writes the screen, compiles it, runs it and fixes what broke. All of it in this tab.
          </p>
          <form
            className="wish-box"
            onSubmit={(e) => {
              e.preventDefault()
              build()
            }}
          >
            <textarea
              ref={box}
              aria-label="What do you want to see?"
              placeholder="A page for…"
              rows={3}
              value={ask}
              onChange={(e) => setAsk(e.target.value)}
              onKeyDown={enter(build)}
            />
            <button type="submit" className="btn btn-main">
              {!seat && !door && run ? 'Watch it get built' : 'Build it'}
              <ArrowRight size={18} aria-hidden />
            </button>
          </form>
          <ul className="wish-ideas">
            {IDEAS.map((idea) => (
              <li key={idea.title}>
                <button type="button" aria-pressed={ask === idea.ask} onClick={() => setAsk(idea.ask)}>
                  {idea.title}
                </button>
              </li>
            ))}
          </ul>
          <Figure className="wish-fig" />
          <Figure className="wish-fig wish-fig-two" delay={0.9} />
        </section>
        <section className="sec sec-tight" ref={doors} aria-labelledby="who-title">
          <h2 id="who-title" className="pixel sec-title">
            Who builds it?
          </h2>
          <p className="sec-lead" role="status">
            {need ??
              'Bring a key of yours, or watch one get built without any. No key ever reaches us: this site has nothing to receive it with.'}
          </p>
          <div className="who">{seats}</div>
        </section>
        {children}
      </>
    )

  const busy = bench.session.status === 'running' || bench.session.status === 'waiting'
  const next = !seat ? runFor(built)?.asks[1]?.ask : undefined
  const asked = bench.session.entries.filter((e) => e.role === 'user').length
  const again = () => {
    clear()
    setBuilt(null)
  }
  return (
    <div className="bench" data-view={view}>
      <Cast session={bench.session} />
      {/* biome-ignore lint/a11y/useSemanticElements: a row of buttons, not a part of a form */}
      <div className="switcher bench-tabs" role="group" aria-label="Look at">
        <button type="button" aria-pressed={view === 'talk'} onClick={() => setView('talk')}>
          Conversation
        </button>
        <button type="button" aria-pressed={view === 'screen'} onClick={() => setView('screen')}>
          {bench.versions.length ? `Screen ${bench.shown}` : 'Screen'}
        </button>
      </div>
      <div className="bench-talk">
        <Talk session={bench.session} onRetry={() => go(null)} onKey={() => setChoosing(true)}>
          {!busy && next && asked === 1 ? (
            <button type="button" className="talk-next" onClick={() => go(next)}>
              {next}
              <ArrowUp size={16} aria-hidden />
            </button>
          ) : null}
          {!busy && !seat && asked > 1 ? (
            <div className="talk-end">
              <p>Now one of your own?</p>
              <button type="button" className="btn btn-main" onClick={() => setChoosing(true)}>
                Use my key
              </button>
              <button type="button" className="btn btn-line" onClick={again}>
                Another idea
              </button>
            </div>
          ) : null}
        </Talk>
        <Say busy={busy} written={!seat} onSay={go} onStop={stop} />
        <p className="bench-foot">
          <button type="button" onClick={() => setChoosing(true)}>
            {seat ? seat.model : 'Written in advance'}
          </button>
          {seat ? (
            <span>
              {count(bench.session.usage.input)} read, {count(bench.session.usage.output)} written
            </span>
          ) : null}
          <button type="button" onClick={again}>
            Start over
          </button>
        </p>
      </div>
      <Screen bench={bench} onShow={show} />
      {choosing ? <SeatDialog onClose={() => setChoosing(false)}>{seats}</SeatDialog> : null}
    </div>
  )
}
