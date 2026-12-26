/* A file may hold up the page once, and never again by itself. While its
   preview is open, a note in this tab's storage says so. A page that crashes
   never takes it back, and one that stood still leaves it there on purpose:
   a reload waits until the page answers again, and would then forget it. The
   next time the file is opened, the person is asked first.

   A page can stop for other reasons too, and asking without need is worse than
   missing one: see `feel`, `write` and `strangers` for what does not count. */

import { Button } from '@iii-dev/console-ui'
import { FileWarning } from '@iii-workers/icons'
import { type ReactNode, useEffect, useLayoutEffect, useState } from 'react'
import { PaneNotice } from './PaneNotice'

const KEY = 'iii-ide-opening:'
/** This page, in its notes: `<page> open` or `<page> stalled:<ms>`. */
const PAGE = Math.random().toString(36).slice(2)
/** The files that this page has open, and in how many panes. */
const opened = new Map<string, number>()
/** The files that were open while the page stood still, for how long it did, and
    how long it has run well with them since: their notes stay. */
const held = new Map<string, { still: number; well: number }>()

const BEAT_MS = 1_000
/** With this long between two beats the page stood still. */
const STILL_MS = 3_000
/** It is forgotten once the page has run this many times as long with the file
    open, or for the time below: then it was not the file, or it is over. */
const WELL_TIMES = 10
const WELL_MS = 300_000
let beat: ReturnType<typeof setInterval> | undefined
let lastBeat = 0
let wasVisible = false
/** The browser may be asking whether to leave, and nothing runs meanwhile. */
let leaving = false

const isVisible = () => document.visibilityState === 'visible'

/** Also called when something happens to a preview or the page: that can come
    before the late beat. A hidden page has slow timers, so it is not judged. */
function feel() {
  const now = performance.now()
  const gap = now - lastBeat
  lastBeat = now
  if (wasVisible && !leaving) {
    for (const path of opened.keys()) {
      const stall = held.get(path)
      if (gap > STILL_MS) held.set(path, { still: Math.max(gap, stall?.still ?? 0), well: 0 })
      else if (stall && (stall.well += gap) >= Math.min(stall.still * WELL_TIMES, WELL_MS)) held.delete(path)
      else continue
      write(path)
    }
  }
  wasVisible = isVisible()
}

/** A beat in time says that no dialog is up any more. */
function onBeat() {
  feel()
  leaving = false
}

/** Storage can be blocked: then every file opens. */
function stored<T>(use: (storage: Storage) => T): T | null {
  try {
    return use(window.sessionStorage)
  } catch {
    return null
  }
}

/** The note as it has to be now. Browsers throw a hidden page away without a
    word, so it has none, except for files that the page stood still with. */
function write(path: string, isLeft = !isVisible()) {
  const stall = held.get(path)
  stored((storage) => {
    if (stall) storage.setItem(KEY + path, `${PAGE} stalled:${Math.round(stall.still)}`)
    else if (opened.has(path) && !isLeft) storage.setItem(KEY + path, `${PAGE} open`)
    else storage.removeItem(KEY + path)
  })
}

function note(path: string) {
  feel()
  if (beat === undefined) {
    // Whatever was asked while no beat came is over.
    leaving = false
    beat = setInterval(onBeat, BEAT_MS)
  }
  opened.set(path, (opened.get(path) ?? 0) + 1)
  write(path)
}

function takeBack(path: string) {
  feel()
  const panes = (opened.get(path) ?? 1) - 1
  opened.set(path, panes)
  if (panes > 0) return
  opened.delete(path)
  write(path)
  if (opened.size > 0) return
  clearInterval(beat)
  beat = undefined
}

/** The pages whose notes were here when this one began. A tab that is
    duplicated takes a copy of them along, and the page that wrote them still
    runs: it is asked, and then they are not about this tab. One that stopped
    cannot answer. */
const strangers = new Set<string>()
const ANSWER_MS = 1_000
/** Panes that wait for that answer. */
const waiting = new Set<() => void>()

const writerOf = (value: string | null) => value?.split(' ')[0] ?? null

function onAnswer() {
  for (const look of waiting) look()
}

function askStrangers() {
  const notes = stored((storage) => Object.keys(storage).filter((key) => key.startsWith(KEY))) ?? []
  const channel = new BroadcastChannel('iii-ide-previews')
  channel.onmessage = ({ data }: MessageEvent<{ ask?: string[]; here?: string }>) => {
    if (data.ask?.includes(PAGE)) channel.postMessage({ here: PAGE })
    if (data.here === undefined || !strangers.delete(data.here)) return
    for (const key of notes) stored((storage) => writerOf(storage.getItem(key)) === data.here && storage.removeItem(key))
    onAnswer()
  }
  for (const key of notes) strangers.add(stored((storage) => writerOf(storage.getItem(key))) ?? '')
  if (strangers.size === 0) return
  channel.postMessage({ ask: [...strangers] })
  setTimeout(() => {
    strangers.clear()
    onAnswer()
  }, ANSWER_MS)
}

if (typeof window !== 'undefined') {
  window.addEventListener?.('pagehide', () => {
    feel()
    for (const path of opened.keys()) write(path, true)
  })
  window.addEventListener?.('beforeunload', () => {
    feel()
    leaving = true
  })
  window.addEventListener?.(
    'visibilitychange',
    () => {
      feel()
      for (const path of opened.keys()) write(path)
    },
    true,
  )
  try {
    askStrangers()
  } catch {
    // No way to ask: a note counts, whoever wrote it.
    strangers.clear()
  }
}

/** What becomes of a file that is about to be opened. */
function begin(path: string): 'opens' | 'waits' | 'asks' {
  const left = opened.has(path) ? null : stored((storage) => storage.getItem(KEY + path))
  if (left === null) return 'opens'
  return strangers.has(writerOf(left) ?? '') ? 'waits' : 'asks'
}

interface PreviewGuardProps {
  /** The whole path: the note is for this file only. */
  path: string
  name: string
  /** Set when the file has a source to show instead. */
  source?: () => void
  children: ReactNode
}

export function PreviewGuard({ path, name, source, children }: PreviewGuardProps) {
  const [step, setStep] = useState(() => begin(path))
  const [noted, setNoted] = useState(false)
  useEffect(() => {
    if (step !== 'waits') return
    const look = () => setStep(begin(path))
    look()
    waiting.add(look)
    return () => {
      waiting.delete(look)
    }
  }, [path, step])
  // Drawing what is inside can already be too much, so it starts in a task of
  // its own: Firefox stores the note only when the task that wrote it is over.
  useLayoutEffect(() => {
    if (step !== 'opens') return
    note(path)
    const next = setTimeout(() => setNoted(true), 0)
    return () => {
      clearTimeout(next)
      takeBack(path)
    }
  }, [path, step])
  if (step !== 'asks') return noted ? children : null
  return (
    <PaneNotice
      Icon={FileWarning}
      title="The page stopped while this file was open"
      path={name}
      detail="It may be more than the page can show."
      actions={
        <>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            onClick={() => {
              held.delete(path)
              setStep('opens')
            }}
          >
            Open anyway
          </Button>
          {source ? (
            <Button type="button" variant="ghost" size="sm" onClick={source}>
              Show source
            </Button>
          ) : null}
        </>
      }
    />
  )
}
