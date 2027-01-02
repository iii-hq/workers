// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { FOLDER_SETTLE_MS } from '@/hooks/use-folder-changes'
import { resetFoldedGroups } from '@/lib/context-groups'
import { resetKnownChecksForTests } from '@/lib/known-checks'
import type { Conversation } from '@/types/chat'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => {
  const handlers = new Map<string, (payload: unknown) => void>()
  const observed: Array<{ source: string; path: unknown; target: string }> = []
  return {
    handlers,
    observed,
    // What `git status --porcelain` lists after its `## ` header.
    status: [] as string[],
    // What `git rev-parse` prints: the top folder, `true`, the git dir, the
    // common dir.
    revParse: '',
    client: {
      browserId: 'tab',
      call: vi.fn(),
      on: (id: string, handler: (payload: unknown) => void) => {
        handlers.set(id, handler)
        return () => handlers.delete(id)
      },
      observe: vi.fn(
        (
          source: { function_id: string; args?: { path?: unknown } },
          target: string,
        ) => {
          const entry = {
            source: source.function_id,
            path: source.args?.path,
            target,
          }
          observed.push(entry)
          return () => observed.splice(observed.indexOf(entry), 1)
        },
      ),
    },
  }
})
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: () => Promise.resolve(mocks.client),
}))
vi.mock('@/lib/panel-context', () => ({ requestPanelOpen: vi.fn() }))

import { ChatContextPanel } from './ChatContextPanel'

const chat: Conversation = {
  id: 'main',
  title: 'main',
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  workingDir: '/work/repo',
}

let root: Root | null = null
let container: HTMLElement | null = null

const wait = (ms: number) =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, ms))
  })

async function render(active = true) {
  container ??= document.createElement('div')
  document.body.appendChild(container)
  root ??= createRoot(container)
  await act(async () => {
    root?.render(
      <TooltipProvider delay={0}>
        <ChatContextPanel
          conversation={chat}
          conversations={[chat]}
          connectionState="connected"
          observers={[]}
          onDisposeObserver={vi.fn()}
          onOpenConversation={vi.fn()}
          shellAvailable
          githubAvailable={false}
          active={active}
        />
      </TooltipProvider>,
    )
  })
  await wait(0)
  return container as HTMLElement
}

/** Deliver `payload` to the handler observing `source`. */
function emit(source: string, payload: unknown) {
  const target = mocks.observed.find((o) => o.source === source)?.target
  expect(target).toBeDefined()
  const id = target?.replace(/::tab$/, '') ?? ''
  mocks.handlers.get(id)?.(payload)
}

const gitStatusReads = () =>
  mocks.client.call.mock.calls.filter(
    ([fn, payload]) =>
      fn === 'shell::exec' &&
      (payload as { args: string[] }).args.includes('status'),
  ).length

beforeEach(() => {
  window.localStorage.clear()
  resetFoldedGroups()
  mocks.status = []
  mocks.revParse = '/work/repo\ntrue\n.git\n.git\n'
  mocks.observed.length = 0
  mocks.handlers.clear()
  mocks.client.call.mockReset()
  mocks.client.call.mockImplementation(
    (fn: string, payload: { args?: string[] }) => {
      if (fn !== 'shell::exec') return Promise.resolve({ items: [] })
      const args = payload.args ?? []
      if (args.includes('status')) {
        return Promise.resolve({
          exit_code: 0,
          stdout: ['## main', ...mocks.status].join('\n'),
        })
      }
      if (args.includes('--show-toplevel'))
        return Promise.resolve({ exit_code: 0, stdout: mocks.revParse })
      return Promise.resolve({ exit_code: 1, stdout: '' })
    },
  )
})

afterEach(() => {
  resetKnownChecksForTests()
  act(() => root?.unmount())
  root = null
  container?.remove()
  container = null
})

describe('ChatContextPanel Changes, live', () => {
  it('watches the working folder for file and repository changes', async () => {
    await render()
    expect(
      mocks.observed.map(({ source, path }) => [source, path]).sort(),
    ).toEqual([
      ['shell::on-changed', '/work/repo'],
      ['shell::on-git-changed', '/work/repo'],
    ])
  })

  it('lists a file created and a file edited without reopening the panel', async () => {
    const view = await render()
    expect(view.querySelector('section[aria-label="Changes"]')).toBeNull()
    const before = gitStatusReads()

    mocks.status = ['?? notes.txt', ' M README.md']
    // A burst of writes is one re-read, after it settles.
    emit('shell::on-changed', { path: 'notes.txt', kind: 'created' })
    emit('shell::on-changed', { path: 'README.md', kind: 'modified' })
    await wait(FOLDER_SETTLE_MS + 50)

    expect(gitStatusReads()).toBe(before + 1)
    const changes = view.querySelector('section[aria-label="Changes"]')
    expect(changes?.textContent).toContain('notes.txt')
    expect(changes?.textContent).toContain('README.md')
  })

  it('skips gitignored paths', async () => {
    await render()
    const before = gitStatusReads()
    emit('shell::on-changed', {
      path: 'dist/out.js',
      kind: 'created',
      ignored: true,
    })
    await wait(FOLDER_SETTLE_MS + 50)
    expect(gitStatusReads()).toBe(before)
  })

  it('stops watching while the panel is collapsed', async () => {
    await render()
    expect(mocks.observed).toHaveLength(2)
    await render(false)
    expect(mocks.observed).toHaveLength(0)
  })
})

describe('ChatContextPanel Project, in a worktree', () => {
  const folderRow = (view: HTMLElement) =>
    view.querySelector('[aria-label^="Folder /work/repo"]')

  it('says which checkout the folder is a worktree of', async () => {
    mocks.revParse =
      '/work/repo\ntrue\n/work/my shop/.git/worktrees/repo\n/work/my shop/.git\n'
    const row = folderRow(await render())
    expect(row?.textContent).toContain('Worktree of')
    expect(row?.querySelector('[title="/work/my shop"]')).not.toBeNull()
    expect(row?.getAttribute('aria-label')).toBe(
      'Folder /work/repo, worktree of /work/my shop',
    )
  })

  it('leaves an ordinary checkout as it is', async () => {
    const row = folderRow(await render())
    expect(row?.textContent).not.toContain('Worktree')
    expect(row?.getAttribute('aria-label')).toBe('Folder /work/repo')
  })
})
