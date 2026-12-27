// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { NewChatFacts } from '@/hooks/use-new-chat-rows'
import { rememberAsked, schedulePrompt } from '@/lib/asked-again'
import { forgetPulls } from '@/lib/new-chat-pulls'
import { shortHash } from '@/lib/new-chat-rows'
import type { Conversation } from '@/types/chat'
import { NewChatRows } from './NewChatRows'
import { REVIEW_CHANGES_PROMPT } from './StarterPrompts'

const engine = vi.hoisted(() => ({
  stored: null as unknown,
  status: '## main\n M a.ts\n?? b.ts\n',
  updates: [] as Record<string, unknown>[],
  pulls: [] as unknown[],
  asked: [] as unknown[],
  noGit: false,
  remote: '',
  changed: undefined as (() => void) | undefined,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'b1',
    on: (_id: string, handler: () => void) => {
      engine.changed = handler
      return () => {}
    },
    observe: () => () => {},
    // As the real one: it needs its client.
    async call(id: string, payload: Record<string, unknown>) {
      if (this?.browserId !== 'b1') throw new TypeError('no client')
      if (id === 'state::get') return engine.stored
      if (id === 'state::update') {
        engine.updates.push(payload)
        return {}
      }
      if (id === 'github::pending') {
        engine.asked.push(payload.repos)
        return { host: 'github.com', repos: [{ items: engine.pulls }] }
      }
      const args = payload.args as string[]
      if (engine.noGit) throw new Error('function_not_found')
      if (args[0] === 'config')
        return { exit_code: engine.remote ? 0 : 1, stdout: engine.remote }
      if (args.includes('status'))
        return { exit_code: 0, stdout: engine.status }
      return { exit_code: 1, stdout: '' }
    },
  }),
}))

const KEY_OF_A = `question:${shortHash('a')}`
vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)

const chat = (id: string, more: Partial<Conversation> = {}): Conversation => ({
  id,
  title: `Chat ${id}`,
  model: null,
  status: 'done',
  started: true,
  messages: [],
  createdAt: 1,
  updatedAt: 1_000,
  ...more,
})
const asks = { statusReason: 'awaiting answer' }
const facts = (conversations: Conversation[]): NewChatFacts => ({
  conversations,
  needs: [],
  finishedUnseen: new Set(),
  seenFailures: new Set(),
  inSight: new Set(['new']),
})

let host: HTMLElement
let root: Root
const onOpenChat = vi.fn()
const onFill = vi.fn()

beforeEach(() => {
  localStorage.clear()
  engine.stored = null
  engine.updates = []
  engine.pulls = []
  engine.asked = []
  engine.noGit = false
  engine.remote = ''
  forgetPulls()
  onOpenChat.mockReset()
  onFill.mockReset()
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
})

const draw = (
  conversations: Conversation[],
  { folder = null as string | null, dormant = false } = {},
) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <NewChatRows
          facts={facts(conversations)}
          chatId="new"
          folder={folder}
          dormant={dormant}
          onOpenChat={onOpenChat}
          onFill={onFill}
        />
      </TooltipProvider>,
    ),
  )
const rows = () => [
  ...host.querySelectorAll<HTMLButtonElement>('[data-new-chat-row]'),
]
const kinds = () => rows().map((row) => row.dataset.newChatRow)
const putAway = (title: string) =>
  act(async () =>
    host
      .querySelector<HTMLButtonElement>(
        `[aria-label^="Put away"][aria-label$="${title}"]`,
      )
      ?.click(),
  )

it('shows nothing when there is nothing to show', async () => {
  await draw([chat('quiet')])
  expect(host.innerHTML).toBe('')
})

it('opens the chat that waits, and only fills in the review of changes', async () => {
  await draw([chat('a', asks)], { folder: '/work/shop' })
  expect(kinds()).toEqual(['question', 'changes'])
  expect(rows()[1].textContent).toContain('2 changed files')
  expect(rows()[1].textContent).toContain('shop · main')
  await act(async () => rows()[0].click())
  expect(onOpenChat).toHaveBeenCalledWith('a')
  await act(async () => rows()[1].click())
  expect(onFill).toHaveBeenCalledWith(REVIEW_CHANGES_PROMPT)
})

it('leaves changes alone while an agent makes them, and reads them again after', async () => {
  const works = chat('a', { status: 'working', workingDir: '/work/shop' })
  await draw([works], { folder: '/work/shop' })
  expect(rows()).toEqual([])
  const before = engine.status
  engine.status = '## main\n M a.ts\n'
  await draw([{ ...works, status: 'done' }], { folder: '/work/shop' })
  expect(rows()[0].textContent).toContain('1 changed file')
  // Back from the editor, where they went on.
  engine.status = before
  await act(async () => window.dispatchEvent(new Event('focus')))
  expect(rows()[0].textContent).toContain('2 changed files')
})

it('brings an unsent chat back once more was written in it', async () => {
  const start = 'Ask the bank about the refunds of the last three months and '
  const draft = (draftText: string) =>
    chat('d', { draft: true, started: false, draftText })
  await draw([draft(`${start}the fees`)])
  expect(kinds()).toEqual(['unsent'])
  await act(async () =>
    host.querySelector<HTMLButtonElement>('[aria-label^="Put away"]')?.click(),
  )
  expect(rows()).toEqual([])
  await draw([draft(`${start}the fees`)])
  expect(rows()).toEqual([])
  await draw([draft(`${start}the fees, and who pays them`)])
  expect(kinds()).toEqual(['unsent'])
  await act(async () => rows()[0].click())
  expect(onOpenChat).toHaveBeenCalledWith('d')
})

it("opens a pull request's chat, else its page, also while an agent works", async () => {
  const open = vi.spyOn(window, 'open').mockReturnValue(null)
  engine.remote = 'remote.origin.url git@github.com:acme/shop.git\n'
  const pull = (number: number, reason: string) => ({
    kind: 'pr',
    repo: 'acme/shop',
    number,
    title: 'Wait for the stock',
    pr: { head_sha: 'c1', checks: { failed: 1 } },
    waits: { reason },
  })
  engine.pulls = [pull(1, 'checks'), pull(2, 'review')]
  const linked = chat('linked', {
    status: 'working',
    workingDir: '/work/shop',
    sessionMetadata: {
      linked_items: [{ url: 'https://github.com/acme/shop/pull/1' }],
    },
  })
  await draw([linked], { folder: '/work/shop' })
  expect(kinds()).toEqual(['pull-checks', 'pull-review'])
  expect(engine.asked).toEqual([['acme/shop']])
  await act(async () => rows()[0].click())
  expect(onOpenChat).toHaveBeenCalledWith('linked')
  expect(open).not.toHaveBeenCalled()
  await act(async () => rows()[1].click())
  expect(open).toHaveBeenCalledWith(
    'https://github.com/acme/shop/pull/2',
    '_blank',
    'noopener,noreferrer',
  )
  open.mockRestore()
  // Another project: the first one's are gone at once.
  engine.remote = ''
  await draw([linked], { folder: '/work/notes' })
  expect(kinds()).toEqual(['changes'])
})

it('finds the pull requests later when git could not be asked at first', async () => {
  engine.remote = 'remote.origin.url git@github.com:acme/shop.git\n'
  engine.pulls = [
    {
      kind: 'pr',
      repo: 'acme/shop',
      number: 1,
      title: 'Wait for the stock',
      waits: { reason: 'review' },
    },
  ]
  engine.noGit = true
  await draw([chat('quiet')], { folder: '/work/shop' })
  expect(rows()).toEqual([])
  engine.noGit = false
  await act(async () => window.dispatchEvent(new Event('focus')))
  expect(kinds()).toEqual(['pull-review', 'changes'])
})

it('offers a schedule for what was asked again and again, and only fills it in', async () => {
  const text = 'Sum up the open invoices'
  const ask = (days: number, sent = text) =>
    rememberAsked(
      { text: sent, folder: null, typed: true, withFiles: false },
      Date.now() - days * 86_400_000,
    )
  for (const day of [3, 2, 1]) ask(day)
  await draw([chat('quiet')])
  expect(kinds()).toEqual(['schedule'])
  expect(rows()[0].textContent).toContain('3 days')
  await act(async () => rows()[0].click())
  expect(onFill).toHaveBeenCalledWith(schedulePrompt(text))
  expect(onOpenChat).not.toHaveBeenCalled()
  // The person adds how often and sends it: nothing is left to offer.
  await act(async () => ask(0, `${schedulePrompt(text)}, on Mondays`))
  expect(rows()).toEqual([])
})

it('says that a chat can go on', async () => {
  const over = Date.now() - 3_600_000
  await draw([
    chat('limited', {
      status: 'error',
      statusFailure: { code: 'llm.usage_limit', resetsAtMs: over },
    }),
  ])
  expect(kinds()).toEqual(['go-on'])
  await act(async () => rows()[0].click())
  expect(onOpenChat).toHaveBeenCalledWith('limited')
})

it('puts a schedule away without telling the engine its words', async () => {
  const text = 'Sum up the open invoices'
  for (const day of [3, 2, 1]) {
    rememberAsked(
      { text, folder: null, typed: true, withFiles: false },
      Date.now() - day * 86_400_000,
    )
  }
  await draw([chat('quiet')])
  await putAway(text)
  expect(rows()).toEqual([])
  expect(engine.updates).toHaveLength(1)
  expect(JSON.stringify(engine.updates)).not.toContain('invoices')
})

it('draws a title as text', async () => {
  const title = '<img src=x onerror=alert(1)> [link](https://example.com)'
  await draw([chat('a', { ...asks, title })])
  expect(rows()[0].textContent).toContain(title)
  expect(host.querySelector('img, a')).toBeNull()
})

it('puts a row away here and with the engine, and the focus moves on', async () => {
  const two = [chat('a', { ...asks, updatedAt: 2_000 }), chat('b', asks)]
  await draw(two)
  await putAway('Chat a')
  expect(rows().map((row) => row.textContent)).toEqual([
    expect.stringContaining('Chat b'),
  ])
  expect(document.activeElement).toBe(rows()[0])
  expect(engine.updates).toEqual([
    {
      scope: 'ade_new_chat',
      key: 'put_away',
      ops: [
        {
          type: 'merge',
          path: [],
          value: { [`${KEY_OF_A}:2000`]: expect.any(Number) },
        },
      ],
    },
  ])
  // The last one goes: the focus is the message box's.
  await putAway('Chat b')
  expect(host.innerHTML).toBe('')
  expect(onFill).toHaveBeenCalledWith('')
  // A new question brings it back.
  await draw([chat('a', { ...asks, updatedAt: 3_000 })])
  expect(kinds()).toEqual(['question'])
})

it('hears what another device put away', async () => {
  await draw([chat('a', asks)])
  expect(kinds()).toEqual(['question'])
  engine.stored = { [`${KEY_OF_A}:1000`]: 1 }
  await act(async () => engine.changed?.())
  expect(rows()).toEqual([])
})

it('tells the engine later what it could not hear', async () => {
  localStorage.setItem(
    'iii-new-chat-put-away',
    JSON.stringify({ [`${KEY_OF_A}:1000`]: 7 }),
  )
  await draw([chat('a', asks)])
  expect(rows()).toEqual([])
  expect(engine.updates).toMatchObject([
    { ops: [{ type: 'merge', value: { [`${KEY_OF_A}:1000`]: 7 } }] },
  ])
})

it('steps back while something is typed', async () => {
  await draw([chat('a', asks)], { dormant: true })
  expect(host.querySelector('section')?.hasAttribute('inert')).toBe(true)
})
