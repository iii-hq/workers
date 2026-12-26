// @vitest-environment jsdom
import { act, type ReactNode, StrictMode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

vi.mock('@iii-dev/console-ui', () => ({
  Button: ({ children, onClick }: { children?: ReactNode; onClick?: () => void }) => (
    <button type="button" onClick={onClick}>{children}</button>
  ),
}))

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
const roots: Root[] = []
let Guard: typeof import('../PreviewGuard').PreviewGuard

/** The pages that run, each with its channel to the others. */
const running = new Set<Channel>()
class Channel {
  onmessage: ((event: { data: unknown }) => void) | null = null
  constructor() {
    running.add(this)
  }
  postMessage(data: unknown) {
    setTimeout(() => {
      if (!running.has(this)) return
      for (const other of running) if (other !== this) other.onmessage?.({ data })
    }, 10)
  }
}
vi.stubGlobal('BroadcastChannel', Channel)
const heard: Parameters<typeof window.addEventListener>[] = []
const listen = window.addEventListener.bind(window)

/** A page that starts beside the ones that run. */
async function loadBeside() {
  vi.resetModules()
  Guard = (await import('../PreviewGuard')).PreviewGuard
}
/** A page that starts: nothing is left of the one before but its storage. */
async function load() {
  running.clear()
  vi.clearAllTimers()
  for (const [type, run, options] of heard.splice(0)) window.removeEventListener(type, run, options)
  await loadBeside()
  // By then it is known that the page before is gone.
  vi.advanceTimersByTime(1_000)
}
beforeEach(async () => {
  vi.useFakeTimers()
  vi.spyOn(window, 'addEventListener').mockImplementation((...args: Parameters<typeof window.addEventListener>) => {
    heard.push(args)
    listen(...args)
  })
  sessionStorage.clear()
  await load()
})
afterEach(() => {
  for (const root of roots.splice(0)) act(() => root.unmount())
  vi.useRealTimers()
  vi.restoreAllMocks()
})

const nextTask = () => act(() => vi.advanceTimersByTime(0))

function show(path: string, source?: () => void, inside: ReactNode = 'the drawing', beforeItDraws?: () => void) {
  const page = document.createElement('div')
  const root = createRoot(page)
  roots.push(root)
  act(() =>
    root.render(
      <StrictMode>
        <Guard path={path} name="a.ipynb" source={source}>
          <p>{inside}</p>
        </Guard>
      </StrictMode>,
    ),
  )
  beforeItDraws?.()
  nextTask()
  const press = (name: string) => {
    act(() => [...page.querySelectorAll('button')].find((button) => button.textContent === name)?.click())
    nextTask()
  }
  return { page, press, close: () => act(() => root.unmount()) }
}
const SENTENCE = 'The page stopped while this file was open'

it('opens a file, and again after it was closed or the page was left', async () => {
  const first = show('/w/a.ipynb')
  expect(first.page.textContent).toBe('the drawing')
  first.close()
  await load()
  const second = show('/w/a.ipynb')
  expect(second.page.textContent).toBe('the drawing')
  window.dispatchEvent(new Event('pagehide'))
  await load()
  expect(show('/w/a.ipynb').page.textContent).toBe('the drawing')
})

it('asks before it opens a file with which the page stopped, and no other', async () => {
  show('/w/a.ipynb')
  // The page is gone, and nobody told it.
  await load()
  const source = vi.fn()
  const { page, press } = show('/w/a.ipynb', source)
  expect(page.textContent).toContain(SENTENCE)
  expect(page.textContent).not.toContain('the drawing')
  expect(show('/w/b.ipynb').page.textContent).toBe('the drawing')
  press('Show source')
  expect(source).toHaveBeenCalledTimes(1)
  press('Open anyway')
  expect(page.textContent).toBe('the drawing')
  // It stopped again.
  await load()
  expect(show('/w/a.ipynb').page.textContent).toContain(SENTENCE)
  // Nobody opened it: another reload still asks.
  await load()
  expect(show('/w/a.ipynb').page.textContent).toContain(SENTENCE)
})

it('has noted the file a task before anything in it is drawn: Firefox stores the note when that task is over', () => {
  const heavy = vi.fn(() => null)
  const Heavy = heavy
  let notes: string[] = []
  show('/w/a.ipynb', undefined, <Heavy />, () => {
    notes = Object.keys(sessionStorage)
    expect(heavy).not.toHaveBeenCalled()
  })
  expect(notes).toEqual(['iii-ide-opening:/w/a.ipynb'])
  expect(heavy).toHaveBeenCalled()
})

it('keeps the note while another pane still shows the file', async () => {
  const first = show('/w/a.ipynb')
  const second = show('/w/a.ipynb')
  expect(second.page.textContent).toBe('the drawing')
  first.close()
  expect(sessionStorage).toHaveLength(1)
  second.close()
  expect(sessionStorage).toHaveLength(0)
})

it('has no source to offer for a file without one, and opens every file when storage is blocked', async () => {
  show('/w/a.png')
  await load()
  expect([...show('/w/a.png').page.querySelectorAll('button')].map((button) => button.textContent)).toEqual(['Open anyway'])
  vi.spyOn(window, 'sessionStorage', 'get').mockImplementation(() => {
    throw new Error('blocked')
  })
  expect(show('/w/a.png').page.textContent).toBe('the drawing')
})

describe('a page that stands still', () => {
  let time = 0
  let visible: DocumentVisibilityState = 'visible'
  beforeEach(() => {
    time = 0
    visible = 'visible'
    vi.spyOn(performance, 'now').mockImplementation(() => time)
    vi.spyOn(document, 'visibilityState', 'get').mockImplementation(() => visible)
  })
  /** Time in which the page answers. */
  const pass = (seconds: number) => {
    for (let n = 0; n < seconds; n++) {
      time += 1_000
      vi.advanceTimersByTime(1_000)
    }
  }
  const leave = async () => {
    window.dispatchEvent(new Event('pagehide'))
    await load()
  }
  const turn = (to: DocumentVisibilityState) => {
    visible = to
    document.dispatchEvent(new Event('visibilitychange'))
  }

  it('forgets a file that opened well, however long it was open', async () => {
    const { close } = show('/w/a.ipynb')
    pass(60)
    close()
    expect(sessionStorage).toHaveLength(0)
    show('/w/a.ipynb')
    pass(60)
    await leave()
    expect(show('/w/a.ipynb').page.textContent).toBe('the drawing')
  })

  it('keeps the note when it is left right after it stood still', async () => {
    show('/w/a.ipynb')
    pass(5)
    time += 30_000
    await leave()
    expect(show('/w/a.ipynb').page.textContent).toContain(SENTENCE)
  })

  it('keeps it when drawing the file took that long, and it is left much later', async () => {
    let drawn = false
    const Heavy = () => {
      if (!drawn) time += 30_000
      drawn = true
      return 'heavy'
    }
    show('/w/a.ipynb', undefined, <Heavy />)
    pass(60)
    await leave()
    expect(show('/w/a.ipynb').page.textContent).toContain(SENTENCE)
  })

  it('asks when the preview was closed too, and forgets it once the file was opened well', () => {
    const first = show('/w/a.ipynb')
    time += 30_000
    first.close()
    // Opened after it: this one had no part in it.
    show('/w/b.ipynb').close()
    expect(Object.keys(sessionStorage)).toEqual(['iii-ide-opening:/w/a.ipynb'])
    const second = show('/w/a.ipynb')
    expect(second.page.textContent).toContain(SENTENCE)
    second.press('Open anyway')
    pass(5)
    second.close()
    expect(sessionStorage).toHaveLength(0)
  })

  it('says in the note who wrote it and why it is there', () => {
    show('/w/a.ipynb')
    const [page, why] = (sessionStorage.getItem('iii-ide-opening:/w/a.ipynb') ?? '').split(' ')
    expect([page.length > 5, why]).toEqual([true, 'open'])
    time += 30_000
    vi.advanceTimersByTime(1_000)
    expect(sessionStorage.getItem('iii-ide-opening:/w/a.ipynb')).toBe(`${page} stalled:30000`)
  })

  it.each([
    ['stays', false],
    ['leaves', true],
  ])('does not count the time in which the browser asks whether to leave, when the person %s', async (_, leaves) => {
    const { close } = show('/w/a.ipynb')
    pass(5)
    window.dispatchEvent(new Event('beforeunload'))
    time += 5_000
    if (leaves) await leave()
    else {
      // Another tab was looked at while the dialog was up.
      turn('hidden')
      turn('visible')
      time += 5_000
      pass(2)
      close()
    }
    expect(sessionStorage).toHaveLength(0)
  })

  it('still sees a page that stood still before that question, after it, or when no file was open', async () => {
    const first = show('/w/a.ipynb')
    time += 30_000
    window.dispatchEvent(new Event('beforeunload'))
    first.close()
    expect(sessionStorage).toHaveLength(1)
    // A link to a mail address asks too, and nobody leaves.
    window.dispatchEvent(new Event('beforeunload'))
    const second = show('/w/b.ipynb')
    time += 30_000
    second.close()
    expect(sessionStorage).toHaveLength(2)
    const third = show('/w/c.ipynb')
    window.dispatchEvent(new Event('beforeunload'))
    pass(1)
    time += 30_000
    third.close()
    expect(sessionStorage).toHaveLength(3)
  })

  it('opens the files of a hidden tab that the browser threw away, but not one that stood still', async () => {
    show('/w/a.ipynb')
    pass(5)
    turn('hidden')
    expect(sessionStorage).toHaveLength(0)
    // Opened out of sight: no note either.
    show('/w/b.ipynb')
    expect(sessionStorage).toHaveLength(0)
    turn('visible')
    expect(sessionStorage).toHaveLength(2)
    time += 30_000
    turn('hidden')
    expect(sessionStorage).toHaveLength(2)
    await load()
    visible = 'visible'
    expect(show('/w/a.ipynb').page.textContent).toContain(SENTENCE)
  })

  it('forgets a short stall once the page has run well for ten times as long', async () => {
    for (const path of ['/w/a.ipynb', '/w/b.ipynb']) show(path)
    pass(5)
    time += 3_100
    pass(20)
    expect(sessionStorage.getItem('iii-ide-opening:/w/a.ipynb')).toContain('stalled')
    pass(25)
    expect(sessionStorage.getItem('iii-ide-opening:/w/a.ipynb')).toContain('open')
    await leave()
    for (const path of ['/w/a.ipynb', '/w/b.ipynb']) expect(show(path).page.textContent).toBe('the drawing')
  })

  it('forgets any after five minutes: a computer that slept looks the same', () => {
    const { close } = show('/w/a.ipynb')
    time += 8 * 3_600_000
    pass(305)
    close()
    expect(sessionStorage).toHaveLength(0)
  })

  it('does not take the slow timers of a hidden page for it, but does see one that was hidden meanwhile', () => {
    const first = show('/w/a.ipynb')
    pass(2)
    turn('hidden')
    time += 60_000
    vi.advanceTimersByTime(1_000)
    time += 60_000
    turn('visible')
    pass(2)
    first.close()
    expect(sessionStorage).toHaveLength(0)
    const second = show('/w/a.ipynb')
    // The person went to another tab and back; the page hears of both afterwards.
    time += 30_000
    turn('hidden')
    turn('visible')
    second.close()
    expect(sessionStorage).toHaveLength(1)
  })
})

describe('a tab that was duplicated', () => {
  it('opens what the first one has open, whatever its notes say, and drops the copies', async () => {
    for (const path of ['/w/a.ipynb', '/w/b.ipynb']) show(path)
    await loadBeside()
    const { page } = show('/w/a.ipynb')
    // Nothing is said before it is known.
    expect(page.textContent).toBe('')
    act(() => vi.advanceTimersByTime(20))
    nextTask()
    expect(page.textContent).toBe('the drawing')
    expect(Object.keys(sessionStorage)).toEqual(['iii-ide-opening:/w/a.ipynb'])
  })

  it('asks when the page that wrote the note does not answer', async () => {
    show('/w/a.ipynb')
    running.clear()
    await loadBeside()
    const { page } = show('/w/a.ipynb')
    act(() => vi.advanceTimersByTime(500))
    expect(page.textContent).toBe('')
    act(() => vi.advanceTimersByTime(500))
    expect(page.textContent).toContain(SENTENCE)
  })

  it('asks at once in a browser that cannot ask other pages', async () => {
    show('/w/a.ipynb')
    vi.stubGlobal('BroadcastChannel', undefined)
    await loadBeside()
    expect(show('/w/a.ipynb').page.textContent).toContain(SENTENCE)
    vi.stubGlobal('BroadcastChannel', Channel)
  })
})
