import type { CodeViewItem } from '@pierre/diffs'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, Fragment, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, vi } from 'vitest'
import type { ChangedFile, FilesAnswer, ItemAnswer } from '../../types'
import type { Notes } from './threads'

const calls = vi.hoisted(() => ({
  callWorker: vi.fn(),
}))
vi.mock('../../api/calls', async (original) => ({
  ...(await original<object>()),
  callWorker: calls.callWorker,
}))
/** As the library does: a deleted file has no new side, a new one no old. */
const isDrawn = (item: CodeViewItem<Notes>) => (note: object) => {
  if (item.type !== 'diff' || !('side' in note)) return true
  const missing = { deleted: 'additions', new: 'deletions' }[
    item.fileDiff.type as string
  ]
  return note.side !== missing
}
// The viewer needs a layout; its slots are what is tested here.
vi.mock('@pierre/diffs/react', () => ({
  CodeView: (props: {
    items: CodeViewItem<Notes>[]
    renderHeaderPrefix: (item: object) => ReactNode
    renderHeaderMetadata: (item: object) => ReactNode
    renderAnnotation: (note: object, item: object) => ReactNode
    renderCodeViewFooter: () => ReactNode
  }) => {
    return (
      <div>
        {props.items.map((item) => (
          <section key={item.id} data-file={item.id}>
            {props.renderHeaderPrefix(item)}
            {props.renderHeaderMetadata(item)}
            {item.collapsed
              ? null
              : item.annotations
                  ?.filter(isDrawn(item))
                  .map((note) => (
                    <Fragment key={note.lineNumber}>
                      {props.renderAnnotation(note, item)}
                    </Fragment>
                  ))}
          </section>
        ))}
        {props.renderCodeViewFooter()}
      </div>
    )
  },
}))

const { FilesTab } = await import('./FilesTab')
const { ItemActionsProvider } = await import('../item-actions')

export const file = (
  path: string,
  more: Partial<ChangedFile> = {},
): ChangedFile => ({
  path,
  status: 'modified',
  additions: 1,
  deletions: 0,
  patch: '@@ -1,2 +1,3 @@\n one\n+two\n three',
  viewed: false,
  ...more,
})
export const part = (
  files: ChangedFile[],
  more: Partial<FilesAnswer> = {},
) => ({
  head_sha: 'aaa',
  version: 'v1',
  files,
  total: files.length,
  threads: [],
  problems: [],
  read_at: '2026-12-01T00:00:00Z',
  refresh_after_ms: 60_000,
  ...more,
})
export const answerAt = (head_sha: string): ItemAnswer => ({
  item: {
    id: 'pull_request:git.example.com/pier/crane#1',
    kind: 'pull_request',
    provider: 'made-up',
    host: 'git.example.com',
    scope: 'pier/crane',
    key: '1',
    label: '#1',
    url: 'https://git.example.com/pier/crane/1',
    title: 'Lift more',
    state: { category: 'open' },
    created_at: '2026-12-01T00:00:00Z',
    updated_at: '2026-12-01T00:00:00Z',
    branch: { head: 'lift', base: 'main', head_sha },
  },
  body: { markup: 'markdown', value: '' },
  talk: [],
  can: [],
  unread: [],
  problems: [],
  read_at: '2026-12-01T00:00:00Z',
  refresh_after_ms: 60_000,
})

let root: Root
export let place: HTMLElement
export let nearTheEnd: () => void

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const seen = new Set<IntersectionObserverCallback>()
  nearTheEnd = () => {
    for (const callback of [...seen])
      callback(
        [{ isIntersecting: true }] as IntersectionObserverEntry[],
        null as never,
      )
  }
  vi.stubGlobal(
    'IntersectionObserver',
    class {
      constructor(private callback: IntersectionObserverCallback) {}
      observe() {
        seen.add(this.callback)
      }
      disconnect() {
        seen.delete(this.callback)
      }
    },
  )
  localStorage.clear()
  calls.callWorker.mockReset()
  place = document.body.appendChild(document.createElement('div'))
  root = createRoot(place)
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

export const settle = () =>
  act(async () => {
    // One reading can lead to the next.
    for (let turn = 0; turn < 5; turn++)
      await new Promise((resolve) => setTimeout(resolve, 3))
  })
export async function show(
  answer: ItemAnswer,
  client = new QueryClient(),
  moved: 'head' | 'base' | null = null,
) {
  await act(async () =>
    root.render(
      <QueryClientProvider client={client}>
        <ItemActionsProvider
          worker="made-up"
          answer={answer}
          latest={answer}
          readAgain={async () => answer}
          service="Made-up"
          moved={moved}
        >
          <FilesTab worker="made-up" answer={answer} visible />
        </ItemActionsProvider>
      </QueryClientProvider>,
    ),
  )
  await settle()
}
export const button = (name: string | RegExp) => {
  const all = [...document.querySelectorAll<HTMLElement>('button')]
  const found = all.find((one) => {
    const label = one.getAttribute('aria-label') ?? one.textContent ?? ''
    return typeof name === 'string' ? label === name : name.test(label)
  })
  if (!found) throw new Error(`No button ${name}`)
  return found
}
export const press = async (name: string | RegExp) => {
  await act(async () => button(name).click())
  await settle()
}
export { calls }
