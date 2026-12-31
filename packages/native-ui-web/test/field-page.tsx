/**
 * The page of field-layout.test.ts: a MessageField in a real browser. The app's bundle is `window.BUNDLE`; what is
 * measured goes to /done.
 */
import { createRoot } from 'react-dom/client'
import type { Json } from '../src/host/catalog'
import { WebHost } from '../src/host/host'
import type { NodeView } from '../src/host/tree'
import { NativeUiStill } from '../src/render/still'
import { HostView } from '../src/render/view'
// @ts-expect-error: esbuild writes the styles beside the script.
import '../src/styles.css'

declare const BUNDLE: string
/** Texts with a look of each kind over them, and the widths they are laid out in. */
declare const TEXTS: { text: string; look: { from: number; to: number; as: string }[] }[]
declare const WIDTHS: number[]

const still = (text: string, look: Json): NodeView => ({
  id: 1,
  type: 'MessageField',
  props: { value: text, look, padding: [14, 18, 8, 18] },
})
const quiet = (ms = 40) => new Promise((done) => setTimeout(done, ms))

async function until(what: () => boolean): Promise<void> {
  for (let i = 0; i < 200 && !what(); i++) await quiet(20)
}

async function run(): Promise<unknown> {
  const root = document.createElement('div')
  root.style.cssText = 'width: 420px; height: 700px'
  document.body.append(root)
  const host = new WebHost({ bundle: BUNDLE, ns: 'test', watchdogMs: 0 })
  createRoot(root).render(<HostView host={host} />)
  host.start()
  await until(() => document.querySelector('.nui-msg-area') !== null)
  const area = document.querySelector('.nui-msg-area') as HTMLTextAreaElement
  const field = document.querySelector('.nui-msg') as HTMLElement
  const tree = () => [...host.tree.nodes.values()].find((n) => n.field)?.field
  const type = async (text: string) => {
    document.execCommand('insertText', false, text)
    await quiet()
  }

  area.focus()
  const heights = [field.offsetHeight]
  for (let i = 1; i < 10; i++) {
    await type('\n')
    heights.push(field.offsetHeight)
  }
  const atTheEnd = field.scrollTop + field.clientHeight === field.scrollHeight
  // The caret goes up out of what is seen, and one letter brings it back.
  field.scrollTop = 0
  await type('x')
  const back = field.scrollTop + field.clientHeight === field.scrollHeight

  // The first line, seen with the padding above it.
  area.setSelectionRange(0, 0)
  await quiet()
  await type('y')
  const atTheStart = field.scrollTop === 0

  // The script writes over it, and one undo brings the person's words back, which the script hears of.
  area.select()
  await type('ask @bi now')
  area.setSelectionRange(7, 7)
  await quiet()
  ;(document.querySelector('[data-testid="complete"]') as HTMLElement).click()
  await quiet(80)
  const written = [area.value, area.selectionStart, tree()?.text]
  document.execCommand('undo')
  await quiet(80)
  const undone = [area.value, tree()?.text, document.querySelector('[data-testid="said"]')?.textContent]
  host.dispose()

  // The drawing breaks its lines as the textarea over it does: the letters are where the caret goes.
  const uneven: unknown[] = []
  for (const { text, look } of TEXTS) {
    for (const width of WIDTHS) {
      const box = document.createElement('div')
      box.style.cssText = `width: ${width}px`
      document.body.append(box)
      createRoot(box).render(<NativeUiStill tree={still(text, look)} />)
      await until(() => box.querySelector('.nui-msg-area') !== null)
      const typed = box.querySelector('.nui-msg-area') as HTMLTextAreaElement
      const drawn = box.querySelector('.nui-msg-drawn') as HTMLElement
      typed.style.height = '0'
      if (typed.scrollHeight !== drawn.offsetHeight) uneven.push([text, width, typed.scrollHeight, drawn.offsetHeight])
      box.remove()
    }
  }
  return { heights, atTheEnd, back, atTheStart, written, undone, uneven }
}

run()
  .catch((err) => ({ error: String(err?.stack ?? err) }))
  .then((said) => fetch('/done', { method: 'POST', body: JSON.stringify(said) }))
