import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, vi } from 'vitest'
import { fillKeptKey } from '@/lib/pasted-keys/store'
import { Composer } from '../Composer'

/** Made up, in the shape of the real thing. */
export const NPM = `npm_${'aB3dEF5gH7jK9mN1pQ2rS4tU6vW8xY0zAbCd'}`
export const OTHER = `npm_${'zZ9yEF5gH7jK9mN1pQ2rS4tU6vW8xY0zAbCd'}`

/** jsdom has neither. */
export class FakeTransfer {
  private readonly data = new Map<string, string>()
  readonly files: File[] = []
  readonly items = { add: (file: File) => this.files.push(file) }
  get types() {
    return [...this.data.keys()]
  }
  setData(type: string, text: string) {
    this.data.set(type, text)
  }
  getData(type: string) {
    return this.data.get(type) ?? ''
  }
}
/** As in Firefox: the constructor takes no `clipboardData`. */
class FakeClipboardEvent extends Event {
  get clipboardData() {
    return new FakeTransfer()
  }
}

let chat = 0
export let session = ''
export let root: Root
export let pane: HTMLElement
export const onSubmit = vi.fn()
const onTextChange = vi.fn()

export function setupComposer() {
  beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    vi.stubGlobal('DataTransfer', FakeTransfer)
    vi.stubGlobal('ClipboardEvent', FakeClipboardEvent)
    // jsdom measures nothing, and Lexical scrolls the caret into view.
    Range.prototype.getBoundingClientRect = () => new DOMRect()
    onSubmit.mockReset()
    onTextChange.mockReset()
    chat += 1
    session = `chat-${chat}`
    mountPane()
  })
  afterEach(async () => {
    await act(async () => root.unmount())
    document.body.innerHTML = ''
    vi.useRealTimers()
    vi.unstubAllGlobals()
  })
}

export function mountPane() {
  pane = document.body.appendChild(document.createElement('section'))
  pane.setAttribute('data-chat-session-id', session)
  root = createRoot(pane.appendChild(document.createElement('div')))
}
export const render = (
  props: Partial<React.ComponentProps<typeof Composer>> = {},
) =>
  act(async () =>
    root.render(
      <Composer
        model="openai::gpt-6-astra"
        modelOptions={[]}
        permissionMode="manual"
        thinkingLevel="default"
        onModelChange={vi.fn()}
        onThinkingLevelChange={vi.fn()}
        onPermissionModeChange={vi.fn()}
        onSubmit={onSubmit}
        onTextChange={onTextChange}
        sessionId={session}
        keepsKeysOut
        {...props}
      />,
    ),
  )
export const editor = () =>
  document.querySelector<HTMLElement>('[contenteditable="true"]') as HTMLElement
export const strip = () => document.querySelector('[data-pasted-keys]')
export const button = (name: string | RegExp) => {
  const found = [...document.querySelectorAll('button')].find((each) => {
    const label = each.getAttribute('aria-label') ?? each.textContent ?? ''
    return typeof name === 'string' ? label === name : name.test(label)
  })
  if (!found) throw new Error(`no button ${name}`)
  return found
}
export const press = (name: string | RegExp) =>
  act(async () => {
    button(name).click()
    await Promise.resolve()
  })
export const paste = (text: string) =>
  act(async () => {
    editor().focus()
    const data = new FakeTransfer()
    data.setData('text/plain', text)
    const event = new FakeClipboardEvent('paste', {
      bubbles: true,
      cancelable: true,
    })
    Object.defineProperty(event, 'clipboardData', { value: data })
    editor().dispatchEvent(event)
  })
export function expectKept(name: string, expected: string) {
  const chip = button(`Remove ${name}`).closest<HTMLElement>('[data-kept-key]')
  const fill = vi.fn(() => false)
  fillKeptKey(session, Number(chip?.dataset.keptKey), fill)
  expect(fill).toHaveBeenCalledWith(expected)
}

export const everSaid = () => JSON.stringify(onTextChange.mock.calls)
