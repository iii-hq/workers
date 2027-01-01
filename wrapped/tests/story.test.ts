/**
 * The player of the story in a browser's place: what the keys, the focus, a
 * hidden pane and reduced motion do. How a slide looks is not in here.
 */
import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { after, afterEach, before, beforeEach, test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { build, type Plugin } from 'esbuild'
import { JSDOM } from 'jsdom'
import { buildHistory } from '../src/history.ts'
import { buildReport } from '../src/report/report.ts'
import { yearBounds } from '../src/year.ts'
import { madeUpYear } from './made-up.ts'

const require = createRequire(import.meta.url)

const ICONS = ['ChevronLeft', 'ChevronRight', 'Copy', 'Download', 'Pause', 'Play', 'RotateCw']
/** What the console gives a page: a button is a button here, and an icon nothing. */
const consoleParts: Plugin = {
  name: 'console-parts',
  setup(builder) {
    builder.onResolve({ filter: /^react/ }, ({ path }) => ({ path: require.resolve(path) }))
    builder.onResolve({ filter: /^@iii-(dev|workers)\// }, ({ path }) => ({ path, namespace: 'console' }))
    builder.onLoad({ filter: /console-ui/, namespace: 'console' }, () => ({
      contents: `
        import { createElement } from 'react'
        export const Button = ({ variant, ...props }) => createElement('button', { type: 'button', ...props })`,
    }))
    builder.onLoad({ filter: /icons/, namespace: 'console' }, () => ({
      contents: ICONS.map((name) => `export const ${name} = () => null`).join('\n'),
    }))
  },
}

const { window } = new JSDOM('<!doctype html><textarea></textarea><main></main>', { pretendToBeVisual: true })
const { document } = window
const chat = document.querySelector('textarea')!
let reducedMotion = false
const motionListeners = new Set<() => void>()
Object.assign(window, {
  matchMedia: (query: string) => ({
    get matches() {
      return reducedMotion && query.includes('reduced-motion')
    },
    addEventListener: (_: string, changed: () => void) => motionListeners.add(changed),
    removeEventListener: (_: string, changed: () => void) => motionListeners.delete(changed),
  }),
  ResizeObserver: class {
    observe() {}
    disconnect() {}
  },
  // Without it React listens for the old, prefixed name of the event.
  AnimationEvent: window.Event,
})
/** The city on the last slides is a path nobody sees here. */
class Path2D {
  moveTo() {}
  lineTo() {}
  closePath() {}
}
/** React waits with one of these, and Node's own would keep the test from ending. */
class MessageChannel {
  port1: { onmessage?: () => void } = {}
  port2 = { postMessage: () => void setImmediate(() => this.port1.onmessage?.()) }
}
Object.assign(globalThis, { Path2D, MessageChannel })
window.HTMLCanvasElement.prototype.getContext = () => null

type Props = { isVisible?: boolean; onClose?: () => void }
let act: { (run: () => Promise<void>): Promise<void>; (run: () => void): void }
let draw: (props: Props) => Promise<void>
let unmount: () => void
let slides: string[]
let closed = 0

before(async () => {
  const names = ['document', 'HTMLElement', 'Element', 'Node', 'ResizeObserver', 'requestAnimationFrame'] as const
  Object.assign(globalThis, {
    window,
    IS_REACT_ACT_ENVIRONMENT: true,
    cancelAnimationFrame: window.cancelAnimationFrame,
  })
  for (const name of names) Object.assign(globalThis, { [name]: (window as unknown as Record<string, unknown>)[name] })
  const { outputFiles } = await build({
    stdin: {
      contents: `
        export { act, createElement } from 'react'
        export { createRoot } from 'react-dom/client'
        export { slidesOf } from './looks'
        export { WrappedStory } from './WrappedStory'`,
      resolveDir: fileURLToPath(new URL('../ui/src/story', import.meta.url)),
    },
    bundle: true,
    write: false,
    format: 'esm',
    jsx: 'automatic',
    plugins: [consoleParts],
  })
  const page = await import(`data:text/javascript;base64,${Buffer.from(outputFiles[0]!.contents).toString('base64')}`)
  const { from, until } = yearBounds(2026, 'UTC')
  const report = buildReport(buildHistory(madeUpYear(2026), from, until), 2026, 'UTC')
  slides = page.slidesOf(report)
  act = page.act
  let root: { render: (node: unknown) => void; unmount: () => void } | undefined
  draw = (props) => {
    root ??= page.createRoot(document.querySelector('main'))
    const all = { report, titles: {}, appearance: 'dark', isVisible: true, onClose: () => closed++, ...props }
    // Awaited, because the story draws once more when its fonts are there.
    return act(async () => root!.render(page.createElement(page.WrappedStory, all)))
  }
  unmount = () => {
    act(() => root?.unmount())
    root = undefined
  }
})
beforeEach(() => {
  closed = 0
  reducedMotion = false
})
afterEach(() => unmount())
after(() => window.close())

const story = () => document.querySelector<HTMLElement>('.hz-root')!
const slide = () => slides.indexOf(document.querySelector<HTMLElement>('.hz-canvas')!.dataset.slide!)
const button = (name: string) =>
  [...document.querySelectorAll('button')].find(({ textContent }) => textContent?.includes(name))
/** A key goes to what has the focus. */
const press = (key: string, rest: KeyboardEventInit = {}) =>
  act(() => {
    const event = new window.KeyboardEvent('keydown', { key, bubbles: true, cancelable: true, ...rest })
    document.activeElement!.dispatchEvent(event)
  })
/** The bar in the pause button runs as long as a slide does, and its end turns the page. */
const bar = () => document.querySelector('.hz-pill-prog')!
const isHeld = () => bar().classList.contains('hold')
const barEnds = () => act(() => void bar().dispatchEvent(new window.Event('animationend', { bubbles: true })))

test('the arrow keys turn a slide, and stop at the first', async () => {
  await draw({})
  assert.ok(document.activeElement === story())
  press('ArrowLeft')
  assert.equal(slide(), 0)
  press('ArrowRight')
  assert.ok(document.querySelector('.hg-curtain'))
  press('ArrowRight')
  assert.equal(slide(), 2)
  press('ArrowLeft')
  assert.equal(slide(), 1)
  press('ArrowRight', { metaKey: true })
  assert.equal(slide(), 1)
})

test('Space pauses and goes on, but a button keeps its own', async () => {
  await draw({})
  press(' ')
  assert.ok(isHeld())
  press(' ')
  assert.ok(!isHeld())
  button('Next')!.focus()
  press(' ')
  assert.ok(!isHeld())
})

test('Escape closes', async () => {
  await draw({})
  press('Escape')
  assert.equal(closed, 1)
})

test('keys typed in a chat beside it do nothing', async () => {
  await draw({})
  chat.focus()
  for (const key of ['ArrowRight', ' ', 'Escape']) press(key)
  assert.deepEqual([slide(), isHeld(), closed], [0, false, 0])
})

test('a slide that turns by itself takes no focus from a chat', async () => {
  await draw({})
  chat.focus()
  barEnds()
  assert.equal(slide(), 1)
  assert.ok(document.activeElement === chat)
})

test('the keys still work when the button that had the focus is gone', async () => {
  await draw({})
  for (let n = 0; n < slides.length - 2; n += 1) press('ArrowRight')
  button('Pause')!.focus()
  press('ArrowRight')
  assert.equal(slide(), slides.length - 1)
  assert.ok(document.activeElement === story())
  press('ArrowLeft')
  assert.equal(slide(), slides.length - 2)
})

test('a hidden pane waits, and goes on when it is shown', async () => {
  await draw({ isVisible: false })
  assert.ok(isHeld())
  await draw({ isVisible: true })
  assert.ok(!isHeld())
})

test('with reduced motion the story waits for the person, also after Replay', async () => {
  reducedMotion = true
  await draw({})
  assert.ok(isHeld())
  for (let n = 0; n < slides.length - 1; n += 1) press('ArrowRight')
  assert.equal(slide(), slides.length - 1)
  press(' ')
  assert.equal(slide(), 0)
  assert.ok(isHeld())
  assert.ok(!document.querySelector('.hg-curtain'))
})

test('the story waits as soon as the person asks for less motion', async () => {
  await draw({})
  assert.ok(!isHeld())
  reducedMotion = true
  act(() => {
    for (const changed of motionListeners) changed()
  })
  assert.ok(isHeld())
  unmount()
  assert.equal(motionListeners.size, 0)
})
