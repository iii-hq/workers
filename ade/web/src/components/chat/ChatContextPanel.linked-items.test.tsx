// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { parseContextItems } from '@/lib/backend/context-items'
import {
  NO_CHAT_CAPABILITIES,
  setChatCapabilitiesForTests,
} from '@/lib/chat-capabilities'
import { resetFoldedGroups } from '@/lib/context-groups'
import { noteChecks, resetKnownChecksForTests } from '@/lib/known-checks'
import type { Conversation } from '@/types/chat'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({ call: vi.fn() }))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: () => Promise.resolve({ call: mocks.call }),
}))
vi.mock('@/lib/panel-context', () => ({ requestPanelOpen: vi.fn() }))

import { ChatContextPanel } from './ChatContextPanel'

const LABEL = 'Pull requests and issues'
const issue = {
  id: 'issue:gitlab.com/acme/shop#7',
  kind: 'issue',
  provider: 'gitlab',
  host: 'gitlab.com',
  scope: 'acme/shop',
  key: '7',
  label: '#7',
  url: 'https://gitlab.com/acme/shop/-/issues/7',
  title: 'The till is stuck',
  state: { category: 'open', name: 'In review' },
}
const pull = {
  id: 'pull_request:github.com/acme/web#482',
  kind: 'pull_request',
  provider: 'github',
  host: 'github.com',
  scope: 'acme/web',
  key: '482',
  label: '#482',
  url: 'https://github.com/acme/web/pull/482',
}
const items = parseContextItems({
  session_id: 'main',
  pull_requests: [
    {
      repo: 'acme/web',
      number: 482,
      url: pull.url,
      title: 'Retry webhook deliveries',
      state: 'open',
      entry_id: 'e-pr',
      source: 'mentioned',
    },
  ],
})

const refusal = {
  code: 'invocation_failed',
  message: 'handler error: harness/invalid_request: No such item',
}

let root: Root | null = null
let container: HTMLElement | null = null

async function render(
  linked: unknown[],
  extra: Partial<Parameters<typeof ChatContextPanel>[0]> = {},
  metadata: Record<string, unknown> = {},
) {
  const conversation: Conversation = {
    id: 'main',
    title: 'main',
    model: null,
    messages: [],
    createdAt: 1,
    updatedAt: 1,
    sessionMetadata: { linked_items: linked, ...metadata },
  }
  container = document.createElement('div')
  document.body.appendChild(container)
  root = createRoot(container)
  await act(async () => {
    root?.render(
      <TooltipProvider delay={0}>
        <ChatContextPanel
          conversation={conversation}
          conversations={[conversation]}
          connectionState="connected"
          observers={[]}
          onDisposeObserver={vi.fn()}
          onOpenConversation={vi.fn()}
          shellAvailable={false}
          githubAvailable={false}
          {...extra}
        />
      </TooltipProvider>,
    )
  })
  return container.querySelector(`section[aria-label="${LABEL}"]`)
}

async function choose(section: Element | null, row: string, entry: string) {
  await act(async () => {
    const menu = section?.querySelector<HTMLButtonElement>(
      `button[aria-label="Actions for ${row}"]`,
    )
    menu?.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }))
    menu?.click()
  })
  const item = [
    ...document.querySelectorAll<HTMLElement>('[role="menuitem"]'),
  ].find((el) => el.textContent?.trim() === entry)
  expect(item, entry).toBeDefined()
  await act(async () => item?.click())
}

beforeEach(() => {
  window.localStorage.clear()
  resetFoldedGroups()
  mocks.call.mockReset()
  mocks.call.mockImplementation((fn: string) =>
    fn === 'harness::link' || fn === 'harness::unlink'
      ? Promise.resolve({})
      : new Promise(() => {}),
  )
  setChatCapabilitiesForTests({
    ...NO_CHAT_CAPABILITIES,
    loaded: true,
    links: true,
  })
})

afterEach(() => {
  resetKnownChecksForTests()
  act(() => root?.unmount())
  container?.remove()
  setChatCapabilitiesForTests(null)
  vi.useRealTimers()
})

describe('what a chat is linked to, in the Context panel', () => {
  it('lists an issue of any service with its own word for the state', async () => {
    const section = await render([issue])
    expect(section?.textContent).toContain('#7The till is stuck')
    expect(section?.textContent).toContain('GitLab · acme/shop')
    expect(section?.textContent).toContain('In review')
  })

  it('shows how an item stands where only the harness says it', async () => {
    const { title, state, ...named } = issue
    mocks.call.mockImplementation((fn: string) =>
      fn === 'harness::links'
        ? Promise.resolve({ items: [{ ...named, title, state }] })
        : new Promise(() => {}),
    )
    const section = await render([named])
    expect(section?.textContent).toContain('#7The till is stuck')
    expect(section?.textContent).toContain('In review')
  })

  it('shows a finished issue as done, and one that was dropped as neither', async () => {
    const closed = (key: string, name?: string) => ({
      ...issue,
      id: `issue:gitlab.com/acme/shop#${key}`,
      label: `#${key}`,
      state: { category: 'closed', name },
    })
    const section = await render([
      closed('1'),
      closed('2', 'Not planned'),
      { ...pull, host: 'gitlab.com', id: 'x', state: { category: 'closed' } },
    ])
    const colors = [
      ...(section?.querySelectorAll('[aria-label^="#"]') ?? []),
    ].map((row) => row.querySelector('span')?.getAttribute('data-color'))
    expect(colors).toEqual(['rose', null, 'purple'])
  })

  it('lists a pull request once, linked and mentioned', async () => {
    const section = await render([pull], { items })
    expect(section?.textContent?.split('Retry webhook')).toHaveLength(2)
    expect(section?.querySelectorAll('[aria-label^="#482"]')).toHaveLength(1)
  })

  it('shows a linked pull request that was dismissed before', async () => {
    const dismissed = { context_dismissed_prs: ['acme/web#482'] }
    expect((await render([pull], { items }, dismissed))?.textContent).toContain(
      '#482',
    )
  })

  it('lists a linked address once, not among the links too', async () => {
    const links = [
      { url: `${issue.url}#note_1`, host: 'gitlab.com', entry_id: 'e-1' },
      { url: `${issue.url}1`, host: 'gitlab.com', entry_id: 'e-2' },
    ]
    await render([issue], {
      items: parseContextItems({ session_id: 'main', links }),
    })
    const section = container?.querySelector('section[aria-label="Links"]')
    expect(section?.textContent).toContain(`${issue.url}1`)
    expect(section?.textContent).not.toContain('#note_1')
  })

  it('shows how the checks of an item stand, and follows what is read', async () => {
    const checks = { total: 22, passed: 13, failed: 0, running: 9 }
    const section = await render([
      { ...issue, id: 'pull_request:gitlab.com/acme/shop!7', checks },
      { ...pull, title: 'Retry', state: { category: 'open' } },
    ])
    const names = () =>
      [...(section?.querySelectorAll('[aria-label]') ?? [])]
        .map((row) => row.getAttribute('aria-label') ?? '')
        .filter((name) => name.includes('checks'))
    expect(section?.textContent).toContain('9/22')
    expect(names()).toEqual([
      '#7 The till is stuck, In review, checks, last known: 9 of 22 running',
    ])
    const pr = { repo: 'acme/web', number: 482 }
    await act(async () =>
      noteChecks(pr, { total: 3, passed: 1, failed: 0, running: 2 }),
    )
    expect(section?.textContent).toContain('2/3')
    expect(names()).toContain('#482 Retry, Open, checks: 2 of 3 running')
  })

  it('says a pull request is linked where nobody read its state', async () => {
    const section = await render([pull], {
      items: parseContextItems({
        session_id: 'main',
        pull_requests: [
          { repo: 'acme/web', number: 482, url: pull.url, source: 'mentioned' },
        ],
      }),
    })
    expect(section?.textContent).toContain('Linked to this chat')
  })

  it('keeps title and state of a linked one that a message only mentions', async () => {
    const known = {
      title: 'Retry webhook deliveries',
      state: { category: 'merged' },
    }
    const onShowInConversation = vi.fn()
    const mention = { repo: 'acme/web', number: 482, source: 'mentioned' }
    const section = await render([{ ...pull, ...known }], {
      onShowInConversation,
      items: parseContextItems({
        session_id: 'main',
        pull_requests: [{ ...mention, url: pull.url, entry_id: 'e-1' }],
      }),
    })
    expect(section?.textContent).toContain('#482Retry webhook deliveries')
    expect(section?.textContent).toContain('Merged')
    expect(section?.querySelectorAll('[aria-label^="#482"]')).toHaveLength(1)
    await choose(section, '#482', 'Show in conversation')
    expect(onShowInConversation).toHaveBeenCalledWith(
      expect.objectContaining({ entryId: 'e-1' }),
    )
  })

  it('reads every linked pull request once, the newest open one first', async () => {
    const number = (n: number, category?: string) => ({
      ...pull,
      id: `pull_request:github.com/acme/web#${n}`,
      key: `${n}`,
      label: `#${n}`,
      url: `https://github.com/acme/web/pull/${n}`,
      ...(category ? { state: { category } } : {}),
    })
    const asked: string[] = []
    mocks.call.mockImplementation(
      (_fn: string, payload?: { args?: string[] }) => {
        if (payload?.args?.[1] === 'view') asked.push(payload.args[2])
        return Promise.resolve({ exit_code: 1, stdout: '' })
      },
    )
    const linked = [pull, number(1), number(2), number(3, 'merged'), number(4)]
    // Linked and mentioned both.
    await render(linked, { items, githubAvailable: true })
    expect(asked).toEqual(['4', '2', '1', '482', '3'])
  })

  it('keeps the title and the place of an item the conversation names', async () => {
    const onShowInConversation = vi.fn()
    const { title: _, state: __, ...bare } = issue
    const extra = {
      onShowInConversation,
      items: parseContextItems({
        session_id: 'main',
        links: [
          // The newest names a comment, and must not name the issue.
          {
            url: `${issue.url}#note_1`,
            host: 'gitlab.com',
            title: 'this comment',
            entry_id: 'e-1',
          },
          {
            url: issue.url,
            host: 'gitlab.com',
            title: 'The till, as the chat says',
            entry_id: 'e-0',
          },
        ],
      }),
    }
    const section = await render([bare], extra)
    expect(section?.textContent).toContain('The till, as the chat says')
    await choose(section, '#7', 'Show in conversation')
    expect(onShowInConversation).toHaveBeenCalledWith(
      expect.objectContaining({ entryId: 'e-1' }),
    )
    act(() => root?.unmount())
    container?.remove()
    // Its worker's own title counts for more.
    expect((await render([issue], extra))?.textContent).toContain(issue.title)
  })

  it('keeps its rows in order once they are read', async () => {
    const number = (n: number) => ({
      ...pull,
      id: `pull_request:github.com/acme/web#${n}`,
      key: `${n}`,
      label: `#${n}`,
      url: `https://github.com/acme/web/pull/${n}`,
    })
    const rows = (section: Element | null) =>
      [...(section?.querySelectorAll('[aria-label^="#"]') ?? [])].map(
        (row) => row.getAttribute('aria-label')?.match(/^#\d+/)?.[0],
      )
    const linked = [number(1), number(2), number(3), number(4)]
    const order = ['#4', '#3', '#2', '#1']
    expect(rows(await render(linked, { githubAvailable: true }))).toEqual(order)
    act(() => root?.unmount())
    container?.remove()
    mocks.call.mockImplementation(
      (_fn: string, payload?: { args?: string[] }) => {
        const [, what, n] = payload?.args ?? []
        return Promise.resolve(
          what === 'view'
            ? {
                exit_code: 0,
                stdout: JSON.stringify({
                  number: Number(n),
                  title: `Change ${n}`,
                  url: `https://github.com/acme/web/pull/${n}`,
                  state: 'OPEN',
                }),
              }
            : { exit_code: 1, stdout: '' },
        )
      },
    )
    const read = await render(linked, { githubAvailable: true })
    expect(read?.textContent).toContain('Change 4')
    expect(rows(read)).toEqual(order)
  })

  it('names the real host of an item that only says GitHub', async () => {
    const section = await render([
      { ...pull, id: 'x', url: 'https://github.example.org/login' },
    ])
    expect(section?.textContent).toContain('github.example.org')
    expect(section?.textContent).not.toContain('GitHub')
    await choose(section, '#482', 'Open in github.example.org')
  })

  it('unlinks an item', async () => {
    await choose(await render([issue]), '#7', 'Unlink')
    expect(mocks.call).toHaveBeenCalledWith('harness::unlink', {
      session_id: 'main',
      items: [issue.id],
    })
  })

  it('unlinks a linked pull request, and only hides a mentioned one', async () => {
    const onDismissPullRequest = vi.fn()
    const extra = { items, onDismissPullRequest }
    await choose(await render([pull], extra), 'acme/web#482', 'Unlink')
    expect(mocks.call).toHaveBeenCalledWith('harness::unlink', {
      session_id: 'main',
      items: [pull.id],
    })
    expect(onDismissPullRequest).toHaveBeenCalledWith('acme/web#482')
    act(() => root?.unmount())
    container?.remove()
    mocks.call.mockClear()
    await choose(await render([], extra), 'acme/web#482', 'Dismiss')
    expect(mocks.call).not.toHaveBeenCalledWith(
      'harness::unlink',
      expect.anything(),
    )
  })

  const dialog = () => document.querySelector('[role="dialog"]')
  const alert = () => dialog()?.querySelector('[role="alert"]')?.textContent
  async function openDialog(section: Element | null) {
    await act(async () =>
      section
        ?.querySelector<HTMLButtonElement>(
          'button[aria-label="Link a pull request or issue"]',
        )
        ?.click(),
    )
    return dialog()?.querySelector('input') ?? null
  }
  async function type(input: HTMLInputElement | null, text: string) {
    await act(async () => {
      if (!input) return
      Object.getOwnPropertyDescriptor(
        HTMLInputElement.prototype,
        'value',
      )?.set?.call(input, text)
      input.dispatchEvent(new Event('input', { bubbles: true }))
    })
  }
  async function submit(input: HTMLInputElement | null) {
    await act(async () => {
      input?.form?.dispatchEvent(
        new Event('submit', { bubbles: true, cancelable: true }),
      )
    })
  }

  it('links by address, and keeps what was typed when it fails', async () => {
    const input = await openDialog(await render([]))
    await submit(input)
    await type(input, 'the till')
    expect(alert()).toContain('https://')
    await submit(input)
    expect(mocks.call).not.toHaveBeenCalledWith(
      'harness::link',
      expect.anything(),
    )
    await type(input, issue.url)
    expect(alert()).toBeUndefined()
    // What the SDK rejects with: the engine's answer, no `Error`.
    mocks.call.mockRejectedValueOnce(refusal)
    await submit(input)
    expect(alert()).toBe('No such item')
    expect(input?.value).toBe(issue.url)
    await submit(input)
    expect(mocks.call).toHaveBeenLastCalledWith('harness::link', {
      session_id: 'main',
      items: [{ url: issue.url }],
      source: 'manual',
    })
    expect(dialog()).toBeNull()
  })

  it('shows which pull request an address names before it is linked', async () => {
    mocks.call.mockImplementation((fn: string) =>
      fn === 'github::exec'
        ? Promise.resolve({
            exit_code: 0,
            stdout: JSON.stringify({
              number: 7,
              title: 'Fix the till',
              url: 'https://github.com/acme/shop/pull/7',
              state: 'OPEN',
              isDraft: true,
            }),
          })
        : new Promise(() => {}),
    )
    const input = await openDialog(await render([], { githubAvailable: true }))
    vi.useFakeTimers()
    await type(input, 'https://github.com/acme/shop/pull/7/files')
    expect(dialog()?.textContent).toContain('acme/shop #7')
    expect(dialog()?.textContent).not.toContain('Fix the till')
    // It asks once the typing settles.
    await act(() => vi.advanceTimersByTimeAsync(500))
    expect(dialog()?.textContent).toContain('Fix the till')
    expect(dialog()?.textContent).toContain('Draft')
    // Another address: the old title must not stay beside it.
    await type(input, 'https://github.com/acme/shop/pull/8')
    expect(dialog()?.textContent).toContain('acme/shop #8')
    expect(dialog()?.textContent).not.toContain('Fix the till')
  })

  it('has something to show with only an issue linked, on a phone too', async () => {
    await render([issue], { phone: true })
    expect(container?.textContent).not.toContain('Nothing gathered yet')
    expect(
      container?.querySelector('[data-context-chip="prs"]')?.textContent,
    ).toBe('PRs1')
  })

  it('shows a sub-agent what its root is linked to', async () => {
    const chat = {
      title: '',
      model: null,
      messages: [],
      createdAt: 1,
      updatedAt: 1,
    }
    const main = {
      ...chat,
      id: 'root',
      sessionMetadata: { linked_items: [issue] },
    }
    const child = { ...chat, id: 'child', parentId: 'root' }
    const section = await render([], {
      conversation: child,
      conversations: [main, child],
    })
    expect(section?.textContent).toContain('#7')
  })

  it('keeps a pull request in sight when it could not be unlinked', async () => {
    const onDismissPullRequest = vi.fn()
    const section = await render([pull], { items, onDismissPullRequest })
    mocks.call.mockImplementation((fn: string) =>
      fn === 'harness::unlink'
        ? Promise.reject(refusal)
        : new Promise(() => {}),
    )
    await choose(section, 'acme/web#482', 'Unlink')
    expect(section?.querySelector('[role="alert"]')?.textContent).toContain(
      'No such item',
    )
    expect(onDismissPullRequest).not.toHaveBeenCalled()
  })

  it('only shows links where the engine cannot write them', async () => {
    setChatCapabilitiesForTests({ ...NO_CHAT_CAPABILITIES, loaded: true })
    const section = await render([issue])
    expect(section?.textContent).toContain('#7')
    expect(
      section?.querySelector('button[aria-label^="Link a pull"]'),
    ).toBeNull()
    act(() => root?.unmount())
    container?.remove()
    const withPull = await render([pull], {
      items,
      onDismissPullRequest: vi.fn(),
    })
    await act(async () =>
      withPull
        ?.querySelector<HTMLButtonElement>(
          'button[aria-label="Actions for acme/web#482"]',
        )
        ?.click(),
    )
    expect(document.body.textContent).toContain('Open on GitHub')
    expect(document.body.textContent).not.toMatch(/Unlink|Dismiss/)
    act(() => root?.unmount())
    expect(await render([])).toBeNull()
  })
})
