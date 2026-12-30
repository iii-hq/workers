'use client'

import { useCallback, useEffect, useRef, useState } from 'react'
import type { Desk, Version } from '@/playground/functions'
import { createLab, type Lab } from '@/playground/lab'
import { Harness, type SessionState } from '@/playground/loop'
import { script } from '@/playground/providers/script'
import type { Run } from '@/playground/runs'
import type { Effort, Provider } from '@/playground/types'

/** Who answers: a provider that already holds its key (nothing here can read it back), and the model asked for. */
export interface Seat {
  provider: Provider
  model: string
  models: string[]
  effort: Effort
}

export interface Bench {
  session: SessionState
  versions: Version[]
  /** The version on the screen, from 1; 0 before there is one. */
  shown: number
  /** What the last try that didn't run said, until one does. */
  trouble: string | null
}

const EMPTY: SessionState = {
  status: 'idle',
  active: null,
  entries: [],
  draft: null,
  hops: [],
  usage: { input: 0, cached: 0, output: 0 },
  problem: null,
  retryAt: null,
}
const NEW: Bench = { session: EMPTY, versions: [], shown: 0, trouble: null }

/** The seat of a written run. */
export const written = (run: Run): Seat => ({
  provider: script(run),
  model: 'written in advance',
  models: [],
  effort: 'medium',
})

const themeOf = () => (document.documentElement.dataset.theme === 'dark' ? 'dark' : 'light')

const fileNote = (why: string, source: string) => `(${why})\n\n\`\`\`tsx\n${source}\n\`\`\``

/** One session of the playground's harness and the versions of the app it made. All of it lives in this tab's memory. */
export function usePlayground() {
  const [bench, setBench] = useState(NEW)
  const lab = useRef<Lab | null>(null)
  const harness = useRef<Harness | null>(null)
  const desk = useRef<Desk | null>(null)
  const latest = useRef(bench)
  latest.current = bench
  /** What the harness said since the last frame: a reply arrives in more pieces than a screen can show. */
  const said = useRef<{ from: Harness; session: SessionState } | null>(null)
  const frame = useRef(0)

  // React's development mode mounts twice: the lab starts again when it is next needed.
  useEffect(
    () => () => {
      harness.current?.stop()
      cancelAnimationFrame(frame.current)
      frame.current = 0
      lab.current?.dispose()
      lab.current = null
    },
    [],
  )

  /** A new session; `base` is the version it goes on from (another provider can't read the last one's session). */
  const start = useCallback((seat: Seat, ask: string, base?: Version) => {
    harness.current?.stop()
    lab.current ??= createLab()
    const theDesk: Desk = {
      title: base?.title ?? '',
      source: base?.source ?? '',
      lab: lab.current,
      theme: themeOf,
      onChecked(title, source, checked) {
        if (desk.current !== theDesk) return
        setBench((b) => {
          if (!checked.ok) return { ...b, trouble: checked.problems[0] ?? 'It did not run' }
          const n = b.versions.length + 1
          return { ...b, versions: [...b.versions, { n, title, source, checked }], shown: n, trouble: null }
        })
      },
    }
    desk.current = theDesk
    const mine = new Harness({
      provider: seat.provider,
      model: seat.model,
      effort: seat.effort,
      desk: theDesk,
      system: async () => (await import('@/playground/guide')).systemPrompt(),
      onState: (session) => {
        said.current = { from: mine, session }
        frame.current ||= requestAnimationFrame(() => {
          frame.current = 0
          const now = said.current
          if (now && harness.current === now.from) setBench((b) => ({ ...b, session: now.session }))
        })
      },
    })
    harness.current = mine
    setBench(base ? { ...NEW, versions: [{ ...base, n: 1 }], shown: 1 } : NEW)
    void mine.send(ask, base && fileNote('The app I have so far is this file:', base.source))
  }, [])

  const say = useCallback((text: string) => {
    const { versions, shown } = latest.current
    const back = shown && shown < versions.length ? versions[shown - 1] : null
    if (!back || !desk.current) return void harness.current?.send(text)
    // The person went back: the model hears of the file it now works on.
    desk.current.source = back.source
    desk.current.title = back.title
    void harness.current?.send(
      text,
      fileNote('I went back to an earlier version. The file is now this one:', back.source),
    )
  }, [])

  return {
    bench,
    start,
    say,
    stop: useCallback(() => harness.current?.stop(), []),
    retry: useCallback(() => void harness.current?.retry(), []),
    use: useCallback((model: string, effort: Effort) => harness.current?.use(model, effort), []),
    show: useCallback((n: number) => setBench((b) => ({ ...b, shown: n })), []),
    clear: useCallback(() => {
      harness.current?.stop()
      harness.current = null
      desk.current = null
      setBench(NEW)
    }, []),
  }
}
