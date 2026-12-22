/**
 * Other people's words on their way to an agent, over the cases that the SDK
 * and every host share (vectors/chat.json), and what a widget may ask for.
 */
import { readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { dirname, join } from 'node:path'
import type { TestHost } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import { app, itemOf, type Json, pressed, type World, world } from './fake'

const SDK = dirname(createRequire(import.meta.url).resolve('@iii-dev/native-ui/catalog.json'))
const CASES: { name: string; text: string; literal: string }[] = JSON.parse(
  readFileSync(join(SDK, 'vectors/chat.json'), 'utf8'),
)
const PULL = { repo: 'acme/shop', number: 482 }

/** The text of the new chat about a failed check, or about the pull request itself. */
async function asked(what: 'check' | 'item', words: string): Promise<string> {
  const w = world()
  const item = itemOf(w, 482)
  if (what === 'check') {
    for (const c of item.pull.checks) if (c.outcome === 'failed') c.name = words
    item.card.pr.checks.broken[0].name = words
    w.day['github::run::failed-log {"repo":"acme/shop","run_id":482001}'].steps[0].lines = words.split('\n')
  } else Object.assign(item, { body: words, card: { ...item.card, title: words } })
  const labels = (m: unknown) => (m as Json).actions.findIndex((a: Json) => a.label === 'Give it to an agent')
  const host = await app(w, { ui: { actionMenu: labels } })
  await host.mount('item', { ...PULL, tab: what === 'check' ? 'checks' : 'about' })
  await host.settle()
  if (what === 'check') {
    await pressed(host, 'log')
    await pressed(host, 'to-agent')
  } else await pressed(host, 'more')
  expect([host.exceptions, host.violations, host.chats.length]).toEqual([[], [], 1])
  const { text } = host.chats[0] as Json
  host.dispose()
  return text
}
const own = (text: string) => text.split('\n').filter((l) => !l.startsWith('>'))
const theirs = (text: string) => text.split('\n').flatMap((l) => /^> (.*)$/.exec(l)?.[1] ?? [])
/** The lines of a text, whatever ends them. */
const lines = (text: string) =>
  text
    .trim()
    .split(/\r\n?|[\n\v\f\u0085\u2028\u2029]/)
    .map((l) => l.trimEnd())
    .filter(Boolean)

describe.each(['item', 'check'] as const)('what others wrote, to an agent: the %s', (what) => {
  it('is quoted line by line, whatever it says, and is the same words', async () => {
    const plain = own(await asked(what, 'words'))
    expect(CASES.length).toBeGreaterThanOrEqual(55)
    for (const { name, text } of CASES.filter((c) => c.text.trim())) {
      const chat = await asked(what, text)
      expect(own(chat), name).toEqual(plain)
      expect(theirs(chat).join('\n'), name).toContain(lines(text).join('\n'))
    }
  })
  it('comes after the person’s own words, so nothing of it is a command', async () => {
    for (const text of ['/compact', '/skill:x', '\n/clear now']) {
      const chat = await asked(what, text)
      expect(chat).toMatch(/^(?:Look at the pull request|A check failed on) acme\/shop#482/)
      expect(chat).not.toMatch(/^[\s>]*\/compact/)
    }
  })
})

describe('a widget', () => {
  const SIZES = { S: [171, 171], M: [358, 171], L: [358, 358], XL: [736, 358] } as const
  /** Every touch it takes: on what can be pressed, and on each row of a list. */
  const touches = (host: TestHost, inst: number): (() => Promise<void>)[] => {
    const out: (() => Promise<void>)[] = []
    const walk = (node: Json) => {
      if (node.props?.visible === false) return
      if (node.type === 'List') {
        for (const { key } of node.items ?? []) out.push(() => host.itemPress(node.id, key))
        return
      }
      if (node.props?.events?.includes('press')) out.push(() => host.press(node.id))
      for (const list of Object.values(node.slots ?? {})) for (const child of list as Json[]) walk(child)
    }
    walk(host.tree(inst) as Json)
    return out
  }
  const open = async (w: World, id: string, size: keyof typeof SIZES) => {
    const host = await app(w)
    const refused: string[] = []
    const inner = host as unknown as { _error(id: number, code: string, message: string): unknown }
    const error = inner._error
    inner._error = function (at, code, message) {
      if (code === 'forbidden') refused.push(message)
      return error.call(this, at, code, message)
    }
    const [wide, high] = SIZES[size]
    const inst = await host.mountWidget(id, {}, { size, w: wide, h: high })
    await host.settle()
    await host.tick(500)
    return { host, inst, refused }
  }
  it.each([
    'waiting',
    'stopped',
    'next',
    'built',
    'repositories',
    'release',
    'agents',
  ])('%s asks nothing and opens no address: a touch opens a page', async (id) => {
    let touched = 0
    for (const size of Object.keys(SIZES) as (keyof typeof SIZES)[]) {
      const first = await open(world(), id, size)
      const count = touches(first.host, first.inst).length
      first.host.dispose()
      for (let i = 0; i < count; i++) {
        const { host, inst, refused } = await open(world(), id, size)
        await touches(host, inst)[i]()
        await host.settle()
        touched++
        expect(refused).toEqual([])
        expect([host.opened, host.dialogs, host.shared, host.saved]).toEqual([[], [], [], []])
        host.dispose()
      }
    }
    if (['stopped', 'next', 'built', 'repositories'].includes(id)) expect(touched).toBeGreaterThan(0)
  })
})
