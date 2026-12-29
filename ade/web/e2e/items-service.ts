import type { Page } from '@playwright/test'
import { registerWorker } from 'iii-sdk'
import type { Item, ListRequest } from '../src/pages/Items/types'
import { expect, type HarnessStack } from './harness-stack'

/**
 * A worker for the pull requests and issues pages, with a made-up service in
 * place of GitHub or GitLab. It is one like any other to the engine: the page
 * finds it by its functions, calls them, and observes its event.
 */
const NAME = 'harbor'
const HOST = 'harbor.example'

export const HEAD = 'a'.repeat(40)
export const NEWER = 'b'.repeat(40)

export const mira = { id: 'mira', name: 'Mira Holt' }

export const pullRequest = (key: string, more: Partial<Item> = {}): Item => ({
  id: `pull_request:${HOST}/quay/tide#${key}`,
  kind: 'pull_request',
  provider: NAME,
  host: HOST,
  scope: 'quay/tide',
  key,
  label: `#${key}`,
  url: `https://${HOST}/quay/tide/pull/${key}`,
  title: `Change ${key}`,
  state: { category: 'open' },
  author: mira,
  created_at: '2026-12-01T10:00:00Z',
  updated_at: '2026-12-02T10:00:00Z',
  branch: { head: `change-${key}`, base: 'main', head_sha: HEAD },
  merge: { state: 'ready' },
  ...more,
})

// biome-ignore lint/suspicious/noExplicitAny: each function has its own input
type Answer = (input: any) => unknown

/** `functions`: by their names behind `harbor::`. What isn't given isn't there. */
export async function serve(
  stack: HarnessStack,
  functions: Record<string, Answer> & { 'items::list': Answer },
  /** What the page needs no clock for. */
  watches?: string[],
) {
  const worker = registerWorker(stack.ready.engine_url, {
    workerName: NAME,
    otel: { enabled: false },
    enableMetricsReporting: false,
  })
  /** What the page has called, in its order. */
  const asked: { name: string; input: Record<string, unknown> }[] = []
  const all: Record<string, Answer> = {
    'items::sources': () => ({
      watches,
      sources: [
        {
          id: `${NAME}:1`,
          provider: NAME,
          name: 'Harbor',
          host: HOST,
          account: mira.id,
          me: mira.id,
          kinds: ['pull_request'],
          states: ['open', 'closed', 'merged', 'all'],
          filters: ['author', 'labels'],
          sorts: ['updated'],
        },
      ],
    }),
    ...functions,
  }
  for (const [name, answer] of Object.entries(all))
    worker.registerFunction(
      `${NAME}::${name}`,
      // The engine adds who called.
      async ({ _caller_worker_id: _, ...input }) => {
        asked.push({ name, input })
        return answer(input)
      },
    )
  const event = `${NAME}::items::on-change`
  worker.registerFunction(event, async (input) => input, {
    localDispatch: false,
    // An observer that brings args is refused where none are declared.
    args_format: {
      type: 'object',
      properties: {
        kinds: { type: 'array' },
        places: { type: 'array' },
        ids: { type: 'array', items: { pattern: '^pull_request:' } },
      },
    },
  })
  // The functions are known to the engine a moment after the worker is.
  try {
    await expect
      .poll(() =>
        stack.invoke(`${NAME}::items::sources`, {}).then(
          () => 'there',
          ({ message }) => String(message),
        ),
      )
      .toBe('there')
  } catch (error) {
    await worker.shutdown()
    throw error
  }
  asked.length = 0
  return {
    asked: (name: string) =>
      asked.filter((one) => one.name === name).map(({ input }) => input),
    /** What the page listens for at the moment. */
    observers: () => worker.observers(event).map(({ args }) => args),
    /** The places the page listens for: those of what is open. */
    places: () =>
      worker.observers(event).flatMap(({ args }) => args?.places ?? []),
    /** Tells what has changed, once the page listens. */
    ring: async (...items: Item[]) => {
      await expect.poll(() => worker.isObserved(event)).toBe(true)
      await worker.call({
        function_id: event,
        payload: {
          event_id: crypto.randomUUID(),
          at: new Date().toISOString(),
          items: items.map(({ id }) => id),
          places: items.map(({ host, scope }) => ({ host, scope })),
          by: 'service',
        },
      })
    },
    stop: async () => {
      await worker.shutdown()
      // The engine notices it a moment later.
      await expect
        .poll(() =>
          stack.invoke(`${NAME}::items::sources`, {}).then(
            () => 'there',
            ({ message }) => String(message),
          ),
        )
        .toContain('not found')
    },
  }
}

/** Never read again by the clock within a test. */
const NOT_SOON_MS = 60 * 60_000

export const listOf = (items: Item[], { kind }: ListRequest) => ({
  items: items.filter((item) => item.kind === kind),
  problems: [],
  read_at: new Date().toISOString(),
  refresh_after_ms: NOT_SOON_MS,
})

export const readingOf = (item: Item, more: object = {}) => ({
  item,
  body: { markup: 'markdown', value: `What ${item.label} is for.` },
  talk: [],
  can: [],
  unread: [],
  problems: [],
  read_at: new Date().toISOString(),
  refresh_after_ms: NOT_SOON_MS,
  ...more,
})

export async function openPullRequests(page: Page, stack: HarnessStack) {
  await page.goto(new URL('#/pull-requests', stack.consoleUrl).href)
  await expect(
    page.getByRole('heading', { name: 'Pull requests', exact: true }).first(),
  ).toBeVisible()
}

export const rowOf = (page: Page, item: Item) =>
  page.locator(`[data-item-id="${item.id}"]`)
