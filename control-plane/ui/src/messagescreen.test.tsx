// @vitest-environment jsdom
// D-80: a long conversation opens at its end, and goes up from there.
import type { Host } from '@iii-dev/console-ui'
import { act, type InputHTMLAttributes, type ReactNode, useEffect, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

vi.mock('@iii-dev/console-ui', async () => {
  const { createElement } = await import('react')
  const none = () => null
  const drop = new Set(['acts', 'variant', 'size', 'asChild', 'label', 'align', 'onSelect'])
  const tag = (name: string) => (p: Record<string, unknown>) => createElement(name, { ...Object.fromEntries(Object.entries(p).filter(([k]) => !drop.has(k))), onClick: p.onClick ?? p.onSelect } as InputHTMLAttributes<HTMLInputElement>)
  const plain = ({ children }: { children?: ReactNode }) => createElement('span', null, children)
  const known: Record<string, unknown> = { Button: tag('button'), IconButton: tag('button'), DropdownMenu: plain, DropdownMenuTrigger: plain, DropdownMenuContent: plain, DropdownMenuItem: tag('button'), useConfirm: () => ({ confirm: async () => true, dialog: null }) }
  return new Proxy(known, { get: (t, k) => (k === 'then' ? undefined : (t[k as string] ?? none)), has: (_, k) => k !== 'then' })
})
vi.mock('@iii-dev/console-ui/format', () => ({ errorCode: () => 'failed', errorMessage: String }))
let reread: (() => void)[] = []
vi.mock('./live', () => ({
  useRead: (_: Host, id: string, read: () => Promise<unknown>) => {
    const [data, setData] = useState<unknown>(null)
    const [n, setN] = useState(0)
    useEffect(() => void read().then(setData), [read, n])
    if (id.startsWith('thread:')) reread = [() => setN((v) => v + 1)]
    return { data, error: null, loading: data == null, refresh: () => setN((v) => v + 1) }
  },
}))
import { MessageScreen, type MessageScreenProps } from './messagescreen'
import type { ThreadMessage } from './types'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

let box: HTMLElement
let root: Root
let all: ThreadMessage[]
let asked: Record<string, unknown>[]
let old = false
let fails = false
const changed = vi.fn()
const message = (n: number, role = 'contact'): ThreadMessage => ({ id: `${n}`, role, text: `m${n}`, at: Date.now() })
/** The machine: up to 100 from the end or, without `newest` in it, from the beginning. */
const host = {
  iii: {
    call: async (fn: string, p: { newest?: boolean; before?: string }) => {
      if (fn !== 'control-plane::messages::thread') return {}
      asked.push(p)
      if (p.before && fails) throw new Error('too long')
      const base = { thread_id: 't', channel: 'telegram', from: { label: 'Jo' }, item_id: 'i', project: null, context: null, brief: null }
      if (old) return { ...base, messages: all.slice(0, 100) }
      const to = p.before ? all.findIndex((m) => m.id === p.before) : all.length
      const from = Math.max(0, to - 100)
      return { ...base, messages: all.slice(from, to), earlier: from > 0 ? all[from]?.id : null }
    },
  },
} as unknown as Host
const props = { host, threadId: 't', projects: [], activities: [], chips: [], now: Date.now(), cloudOf: () => null, onBack: () => undefined, onChanged: changed, onOpenChannel: () => undefined, onOpenChannels: () => undefined } as unknown as MessageScreenProps

const said = () => [...box.querySelectorAll('.cp-ms-bub')].map((b) => b.textContent)
const ends = () => [said()[0], said().at(-1), said().length]
const press = (name: string) => act(async () => [...box.querySelectorAll('button')].find((b) => b.textContent === name)?.click())
const has = (name: string) => [...box.querySelectorAll('button')].some((b) => b.textContent === name)
const comes = (...m: ThreadMessage[]) => act(async () => (all.push(...m), reread[0]?.()))

beforeEach(async () => {
  Element.prototype.scrollIntoView = () => undefined
  vi.stubGlobal('ResizeObserver', class { observe() {} disconnect() {} })
  asked = []
  old = false
  fails = false
  changed.mockClear()
  sessionStorage.clear()
  all = Array.from({ length: 230 }, (_, i) => message(i + 1))
  box = document.createElement('div')
  document.body.append(box)
  root = createRoot(box)
})
afterEach(() => {
  act(() => root.unmount())
  box.remove()
  vi.unstubAllGlobals()
})
const open = () => act(async () => root.render(<MessageScreen {...props} />))

it('opens at the newest, and goes up to where it began', async () => {
  await open()
  expect(asked[0]).toMatchObject({ limit: 100, newest: true })
  expect(ends()).toEqual(['m131', 'm230', 100])
  await press('Load earlier')
  expect(asked.at(-1)).toMatchObject({ before: '131' })
  expect(ends()).toEqual(['m31', 'm230', 200])
  await press('Load earlier')
  expect(ends()).toEqual(['m1', 'm230', 230])
  expect(has('Load earlier')).toBe(false)
})

it('keeps what was read above when something new comes, with no hole and nothing twice', async () => {
  await open()
  await press('Load earlier')
  await comes(message(231), message(232))
  expect(said()).toEqual(all.slice(30).map((m) => m.text))
  expect(has('Load earlier')).toBe(true)
  // More came than one read brings: what is above would hide a hole, so it is read again on the way up.
  await comes(...Array.from({ length: 150 }, (_, i) => message(300 + i)))
  expect(ends()).toEqual(['m350', 'm449', 100])
})

it("sees the agent's answer in a conversation with more than one read", async () => {
  await open()
  await press('Let the agent answer')
  await press('Load earlier')
  expect(changed).not.toHaveBeenCalled()
  await comes(message(231, 'agent'))
  expect(changed).toHaveBeenCalledTimes(1)
})

it('says when the earlier ones did not load, and tries again', async () => {
  await open()
  fails = true
  await press('Load earlier')
  expect(box.textContent).toContain("They didn't load.")
  fails = false
  await press('Try again')
  expect(ends()).toEqual(['m31', 'm230', 200])
})

it('reads an older control plane as before: from the beginning, and no way up', async () => {
  old = true
  await open()
  expect(ends()).toEqual(['m1', 'm100', 100])
  expect(has('Load earlier')).toBe(false)
})
