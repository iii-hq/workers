/** The page of layer-layout.test.ts: what a Box has over the page, in a real browser. What is measured goes to /done. */
import { createRoot } from 'react-dom/client'
import { WebHost } from '../src/host/host'
import { HostView } from '../src/render/view'
// @ts-expect-error: esbuild writes the styles beside the script.
import '../src/styles.css'

declare const BUNDLE: string

const quiet = (ms = 60) => new Promise((done) => setTimeout(done, ms))
const tagged = (tag: string) => {
  const el = document.querySelector<HTMLElement>(`[data-testid="${tag}"]`)
  if (!el) throw new Error(`nothing is tagged ${tag}: ${document.querySelector('.nui-root')?.innerHTML.slice(0, 4000)}`)
  return el
}
const at = (el: Element | null) => {
  if (!el) return null
  const r = el.getBoundingClientRect()
  return [r.left, r.top, r.width, r.height].map(Math.round)
}
/** As a mouse does it: over, down, up and the click. */
function mouse(el: Element, what: 'over' | 'press', type = 'mouse') {
  const r = el.getBoundingClientRect()
  const how = { bubbles: true, cancelable: true, clientX: r.left + 3, clientY: r.top + 3, pointerType: type }
  for (const name of ['pointerover', 'pointermove']) el.dispatchEvent(new PointerEvent(name, how))
  if (what === 'over') return
  for (const name of ['pointerdown', 'pointerup']) el.dispatchEvent(new PointerEvent(name, how))
  el.dispatchEvent(new MouseEvent('click', how))
}

async function run(): Promise<unknown> {
  document.body.style.margin = '0'
  const root = document.createElement('div')
  root.style.cssText = 'width: 900px; height: 700px'
  document.body.append(root)
  const host = new WebHost({ bundle: BUNDLE, ns: 'test', watchdogMs: 0, env: { windowClass: 'wide' } })
  createRoot(root).render(<HostView host={host} />)
  host.start()
  for (let i = 0; i < 200 && !document.querySelector('[data-testid="more"]'); i++) await quiet(20)
  const layer = () => document.querySelector('.nui-above')
  const hover = () => document.querySelector('.nui-hover')
  const said = () => tagged('said').textContent
  const row = (i: number) => document.querySelectorAll('[data-hover]')[i]

  // The page has come in by then.
  await quiet(400)
  const before = at(tagged('log'))
  const none = at(layer())
  mouse(tagged('more'), 'press')
  await quiet()
  const panel = { box: at(tagged('foot')), layer: at(layer()), log: at(tagged('log')) }
  mouse(tagged('in'), 'press')
  await quiet()
  const pressedIn = [said(), layer() !== null]
  // A press on a button outside takes the layer away, and does nothing else.
  mouse(tagged('other'), 'press')
  await quiet()
  const pressedOut = [said(), layer() !== null]
  mouse(tagged('other'), 'press')
  await quiet()
  const pressedAgain = said()
  mouse(tagged('more'), 'press')
  await quiet()
  window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', cancelable: true }))
  await quiet()
  const escaped = [said(), layer() !== null]

  mouse(row(1), 'over')
  await quiet()
  const over = { row: at(row(1)), hover: at(hover()), first: null as unknown }
  mouse(tagged('reply'), 'press')
  await quiet()
  const replied = said()
  mouse(row(0), 'over')
  await quiet()
  over.first = { row: at(row(0)), hover: at(hover()), log: at(tagged('log')) }
  mouse(tagged('other'), 'over')
  await quiet()
  const left = hover() !== null
  mouse(row(1), 'over', 'touch')
  await quiet()
  const touched = hover() !== null
  return { none, before, panel, pressedIn, pressedOut, pressedAgain, escaped, over, replied, left, touched }
}

run()
  .catch((err) => ({ error: String(err?.stack ?? err) }))
  .then((said) => fetch('/done', { method: 'POST', body: JSON.stringify(said) }))
