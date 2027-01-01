// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { createPartKind, type PartOffer } from '@/lib/parts/part-kind'
import { PartChoices } from './use-part-choices'

const engine = vi.hoisted(() => ({
  value: null as string | null,
  /** What an observer of the entry is told to do at a change. */
  changed: undefined as (() => void) | undefined,
  /** Lets the page's own save come back. */
  saved: () => {},
}))
vi.mock('@/lib/part-entries', async (original) => ({
  ...(await original<object>()),
  loadPartChoice: async () => engine.value,
  storePartChoice: (_: string, value: string) =>
    new Promise<void>((done) => {
      engine.value = value
      engine.saved = done
    }),
}))
vi.mock('@/lib/observe-events', () => ({
  subscribeObserved: async (_: string, __: object, changed: () => void) => {
    engine.changed = changed
    return () => {}
  },
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ addConnectionStateListener: () => () => {} }),
}))

afterEach(() => localStorage.clear())

it('follows a choice another device made while its own was being stored', async () => {
  ;(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true
  const kind = createPartKind<PartOffer>({
    entry: 'console-test',
    standard: 'ade:one',
  })
  for (const key of ['ade:one', 'ade:two', 'ade:three'])
    kind.offer({ key, title: key })
  const root = createRoot(document.createElement('div'))
  /** Until the page is there, however long the machine takes. */
  const until = (there: () => void) =>
    vi.waitFor(async () => {
      await act(async () => undefined)
      there()
    })
  await act(async () =>
    root.render(
      <QueryClientProvider client={new QueryClient()}>
        <PartChoices kinds={[kind]} />
      </QueryClientProvider>,
    ),
  )
  await until(() => expect(engine.changed).toBeDefined())
  act(() => kind.choose('ade:two'))
  await until(() => expect(engine.value).toBe('ade:two'))
  // The other device's choice is the later one, and its news comes first.
  engine.value = 'ade:three'
  await act(async () => {
    engine.changed?.()
    engine.saved()
  })
  await until(() => expect(kind.view().wanted).toBe('ade:three'))
  act(() => root.unmount())
})
