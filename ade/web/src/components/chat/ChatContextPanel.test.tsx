// @vitest-environment jsdom

import { act, type ReactNode, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { SessionObserverInfo } from '@/lib/backend/observers'
import { resetFoldedGroups, setSectionHidden } from '@/lib/context-groups'
import { scopedContextSection } from '@/lib/ui-loader'
import { registerExtContextSection } from '@/lib/ui-slots'
import type { Conversation, Message } from '@/types/chat'
import type {
  ContextSectionProps,
  ContextSectionSummary,
} from '@/types/injectable-ui'
import type { FinishedChecklist } from './checklist/checklist'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({
  call: vi.fn(),
  requestPanelOpen: vi.fn(),
  askAgent: vi.fn(),
  dismiss: vi.fn(),
  unregister: vi.fn(),
  autoFix: vi.fn(),
  openConversation: vi.fn(),
}))

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: () => Promise.resolve({ call: mocks.call }),
}))
vi.mock('@/lib/panel-context', () => ({
  requestPanelOpen: mocks.requestPanelOpen,
}))

import {
  LIVE_CHECKS_MS,
  MISSED_READS,
  SLOW_ROUND,
} from '@/hooks/use-live-checks'
import { ChatContextPanel } from './ChatContextPanel'

const GIT: Record<string, string> = {
  status: '## feat/x...origin/feat/x [ahead 2]\n M a.ts\n?? b.ts\n',
  diff: '5\t1\ta.ts\n',
}

function respond(fn: string, payload: Record<string, unknown> = {}) {
  if (fn === 'ade::context::list') return Promise.resolve({ items: [] })
  if (fn === 'shell::scm::repository')
    return Promise.resolve({ repository: 'o/r', host: 'github.com' })
  if (fn === 'shell::exec') {
    const args = payload.args as string[]
    const verb = args.find((arg) => arg in GIT) ?? ''
    return Promise.resolve({ exit_code: 0, stdout: GIT[verb] ?? '' })
  }
  if (fn === 'github::exec') {
    const args = payload.args as string[]
    const out = (value: unknown) =>
      Promise.resolve({
        value: { exit_code: 0, stdout: JSON.stringify(value), stderr: '' },
      })
    if (args[1] === 'list') {
      return out([
        {
          number: 9,
          title: 'Branch PR',
          url: 'https://github.com/o/r/pull/9',
          state: 'OPEN',
          headRefName: 'feat/x',
          additions: 447,
          deletions: 50,
          autoMergeRequest: null,
        },
      ])
    }
    if (args[1] === 'checks') return out([{ bucket: 'fail' }])
    if (args[0] === 'api') {
      return Promise.resolve({
        value: { exit_code: 0, stdout: 'me\n', stderr: '' },
      })
    }
    if (args[1] === 'view') {
      return out({
        state: 'OPEN',
        mergeable: 'MERGEABLE',
        reviews: [{ author: { login: 'bot' }, state: 'COMMENTED' }],
      })
    }
    return Promise.resolve({ value: { exit_code: 0, stdout: '', stderr: '' } })
  }
  if (fn === 'kanban::config::info') {
    return Promise.resolve({
      columns: [
        { id: 'in_review', label: 'In review' },
        { id: 'done', label: 'Done' },
      ],
    })
  }
  if (fn === 'kanban::ticket::list') {
    return Promise.resolve({
      tickets: [
        ticketRow('u-141', 'KAN-141', 'Filters by label', 'in_review', 'high'),
        ticketRow('u-117', 'KAN-117', 'Empty board', 'done', 'low'),
      ],
    })
  }
  return Promise.reject(new Error(`unexpected ${fn}`))
}

function ticketRow(
  id: string,
  key: string,
  title: string,
  status: string,
  priority: string,
) {
  return { id, key, title, status, priority, deleted_at: null }
}

function chat(id: string, extra: Partial<Conversation> = {}): Conversation {
  return {
    id,
    title: id,
    model: null,
    messages: [],
    createdAt: 1,
    updatedAt: Date.now(),
    ...extra,
  }
}

const say = (content: string): Message => ({
  id: `m-${content.length}`,
  role: 'assistant',
  content,
  createdAt: 1,
})

let root: Root | null = null
let container: HTMLElement | null = null

async function render(
  main: Conversation,
  {
    conversations = [main],
    active = true,
    githubAvailable = true,
    kanbanAvailable = false,
    observers = [],
    finishedChecklists,
    phone,
    rerender = false,
  }: {
    conversations?: Conversation[]
    active?: boolean
    githubAvailable?: boolean
    kanbanAvailable?: boolean
    observers?: SessionObserverInfo[]
    finishedChecklists?: FinishedChecklist[]
    phone?: boolean
    /** Render again into the root of the last render (new props). */
    rerender?: boolean
  } = {},
) {
  if (!rerender || !root || !container) {
    container = document.createElement('div')
    document.body.appendChild(container)
    root = createRoot(container)
  }
  await act(async () => {
    root?.render(
      <TooltipProvider delay={0}>
        <ChatContextPanel
          conversation={main}
          conversations={conversations}
          connectionState="connected"
          observers={observers}
          onDisposeObserver={mocks.unregister}
          onOpenConversation={mocks.openConversation}
          shellAvailable
          githubAvailable={githubAvailable}
          kanbanAvailable={kanbanAvailable}
          active={active}
          onAskAgent={mocks.askAgent}
          onDismissPullRequest={mocks.dismiss}
          onAutoFixChange={mocks.autoFix}
          finishedChecklists={finishedChecklists}
          phone={phone}
        />
      </TooltipProvider>,
    )
  })
  // The git read, then the PR read it unlocks, then their state updates.
  for (let i = 0; i < 4; i += 1) {
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 0))
    })
  }
  return container
}

const byText = (text: string) =>
  [...(container?.querySelectorAll('*') ?? [])].find(
    (el) => el.childElementCount === 0 && el.textContent?.trim() === text,
  ) as HTMLElement | undefined

beforeEach(() => {
  window.localStorage.clear()
  resetFoldedGroups()
  mocks.call.mockReset()
  mocks.call.mockImplementation(respond)
  mocks.requestPanelOpen.mockReset()
  mocks.askAgent.mockReset()
  mocks.dismiss.mockReset()
  mocks.unregister.mockReset()
  mocks.autoFix.mockReset()
  mocks.openConversation.mockReset()
})

afterEach(() => {
  act(() => root?.unmount())
  container?.remove()
  root = null
  container = null
})

describe('ChatContextPanel', () => {
  it('shows the folder, branch, grouped changes and the branch PR', async () => {
    const view = await render(chat('main', { workingDir: '/work/repo' }))
    const text = view.textContent ?? ''
    expect(text).toContain('repo')
    expect(text).toContain('feat/x')
    expect(text).toContain('2 ahead')
    expect(text).toContain('2 changed files')
    expect(text).toContain('+5')
    expect(text).toContain('−1')
    expect(text).toContain('Branch PR')
    expect(text).toContain('#9 · open')
    expect(text).toContain('1 failing')
  })

  it('opens the IDE source control from the changes row', async () => {
    await render(chat('main', { workingDir: '/work/repo' }))
    act(() => byText('2 changed files')?.click())
    expect(mocks.requestPanelOpen).toHaveBeenCalledWith({
      pageId: 'ide',
      context: { type: 'source-control', cwd: '/work/repo' },
    })
  })

  it('lists each changed file in Changes and opens it in the IDE', async () => {
    const view = await render(chat('main', { workingDir: '/work/repo' }))
    const changes =
      view.querySelector<HTMLElement>('[data-section="changes"]') ??
      [...view.querySelectorAll<HTMLElement>('section, div')].find((el) =>
        el.textContent?.startsWith('Changes'),
      )
    expect(changes?.textContent).toContain('a.ts')
    expect(changes?.textContent).toContain('b.ts')
    const modified = view.querySelector('[aria-label="a.ts, modified"]')
    const created = view.querySelector('[aria-label="b.ts, created"]')
    expect(modified?.textContent).toContain('M')
    expect(modified?.textContent).toContain('+5')
    expect(created?.textContent).toContain('A')
    act(() => (modified as HTMLElement | null)?.click())
    expect(mocks.requestPanelOpen).toHaveBeenCalledWith({
      pageId: 'ide',
      context: { type: 'file', path: '/work/repo/a.ts' },
    })
  })

  it('keeps row status out of the slot the recipe hides on hover', async () => {
    await render(chat('main', { workingDir: '/work/repo' }))
    for (const text of ['+5', '2 ahead']) {
      expect(byText(text)?.closest('.iii-ui-tree-item__trailing')).toBeNull()
    }
  })

  it('never nests a button inside a button-role row', async () => {
    const view = await render(
      chat('main', {
        workingDir: '/work/repo',
        messages: [say('see https://docs.example.com/guide')],
      }),
    )
    expect(view.querySelectorAll('[role="button"] button')).toHaveLength(0)
    expect(view.querySelectorAll('button button')).toHaveLength(0)
  })

  it('caps sub-agents at five and expands the rest in place', async () => {
    const main = chat('main')
    const children = Array.from({ length: 8 }, (_, i) =>
      chat(`id-${i + 1}`, {
        title: `helper-${i + 1}`,
        parentId: 'main',
        status: 'done',
      }),
    )
    const view = await render(main, { conversations: [main, ...children] })
    expect(view.textContent).toContain('Show 3 more')
    expect(view.textContent).not.toContain('helper-8')
    act(() => byText('Show 3 more')?.click())
    expect(view.textContent).toContain('helper-8')
    expect(view.textContent).toContain('Show less')
  })

  it('lists sub-agents of every depth in tree order, whatever their status', async () => {
    const main = chat('main')
    const done = chat('d', {
      title: 'done-child',
      parentId: 'main',
      status: 'done',
    })
    const running = chat('r', {
      title: 'running-grandchild',
      parentId: 'd',
      status: 'working',
    })
    const view = await render(main, { conversations: [main, done, running] })
    const text = view.textContent ?? ''
    expect(text).toContain('running-grandchild')
    // The parent before its child: a row never jumps when its status
    // changes, which is what opening it does.
    expect(text.indexOf('done-child')).toBeLessThan(
      text.indexOf('running-grandchild'),
    )
  })

  it('marks an ended sub-agent with a quiet dot, never the live green', async () => {
    // The chat's sub-agent card says "Ended" with no green; the panel row
    // showed a green dot beside it that read as "active" (QA 2026-11-16).
    const main = chat('main')
    const ended = chat('e', {
      title: 'ended-child',
      parentId: 'main',
      status: 'done',
    })
    const view = await render(main, { conversations: [main, ended] })
    // The row frame: the open button, then its status and its menu.
    const row = view.querySelector('[aria-label$="(completed)"]')?.parentElement
    expect(row).not.toBeNull()
    expect(row?.querySelector('.bg-ok')).toBeNull()
    expect(row?.querySelector('.bg-accent')).toBeNull()
    expect(row?.querySelector('.bg-ink-ghost')).not.toBeNull()
    expect(view.textContent).not.toContain('1 active')
  })

  it('survives a link with a malformed escape', async () => {
    const view = await render(
      chat('main', {
        messages: [say('call https://api.example.com/users/%s now')],
      }),
    )
    expect(view.textContent).toContain('users/%s')
  })

  it('reads nothing while the panel is out of sight', async () => {
    await render(chat('main', { workingDir: '/work/repo' }), { active: false })
    expect(mocks.call).not.toHaveBeenCalled()
  })

  it('reads the branch PR with gh when the github worker is absent', async () => {
    mocks.call.mockImplementation(
      (fn: string, payload: Record<string, unknown> = {}) => {
        if (fn === 'shell::exec' && payload.command === 'gh') {
          return Promise.resolve({
            exit_code: 0,
            stdout: JSON.stringify([
              {
                number: 12,
                title: 'Via gh',
                url: 'https://github.com/o/r/pull/12',
                state: 'MERGED',
                headRefName: 'feat/x',
              },
            ]),
          })
        }
        return respond(fn, payload)
      },
    )
    const view = await render(chat('main', { workingDir: '/work/repo' }), {
      githubAvailable: false,
    })
    expect(view.textContent).toContain('Via gh')
    expect(
      mocks.call.mock.calls.some(([fn]) => fn.startsWith('github::')),
    ).toBe(false)
  })

  it('lists the pictures and files of the chat under Assets', async () => {
    const write = (
      id: string,
      functionId: string,
      path: string,
      output: unknown = { bytes_written: 5 },
    ): Message => ({
      id,
      role: 'function-call',
      functionId,
      input: { path, content: 'hello' },
      output,
      createdAt: 2,
    })
    const view = await render(
      chat('main', {
        workingDir: '/work/repo',
        messages: [
          {
            id: 'u1',
            role: 'user',
            content: 'see',
            createdAt: 1,
            attachments: [
              {
                id: 'a1',
                name: 'shot.png',
                size: 3,
                type: 'image/png',
                dataUrl: 'data:image/png;base64,AAAA',
              },
              {
                id: 'a2',
                name: 'spec.pdf',
                size: 2048,
                type: 'application/pdf',
                attachmentId: 'att-2',
              },
            ],
          },
          write('w1', 'shell::fs::write', '/tmp/out/report.html'),
          // Inside the folder: already among its changes.
          write('w2', 'shell::fs::write', '/work/repo/src/a.ts'),
          write('w3', 'shell::fs::write', '/tmp/out/failed.txt', {
            error: { kind: 'io' },
          }),
          write('w4', 'sandbox::fs::write', '/workspace/out.txt'),
        ],
      }),
    )
    // Assets split into Images and Attachments (chat-projects D11).
    const pictures = view.querySelector('section[aria-label="Images"]')
    expect(pictures?.querySelector('button')?.textContent).toContain('1')
    expect(pictures?.querySelector('[data-direction="sent"]')).not.toBeNull()
    const assets = view.querySelector('section[aria-label="Attachments"]')
    expect(assets?.querySelector('button')?.textContent).toContain('2')
    const img = view.querySelector('img[src="data:image/png;base64,AAAA"]')
    expect(img?.closest('button')?.getAttribute('aria-label')).toBe(
      'View shot.png',
    )
    expect(assets?.textContent).toContain('2kb')
    expect(assets?.textContent).not.toContain('a.ts')
    expect(assets?.textContent).not.toContain('failed.txt')
    expect(assets?.textContent).not.toContain('out.txt')
    expect(
      view.querySelector('button[aria-label="Download spec.pdf"]'),
    ).not.toBeNull()
    act(() =>
      (
        view.querySelector(
          'button[aria-label="Open report.html in the IDE"]',
        ) as HTMLButtonElement
      ).click(),
    )
    expect(mocks.requestPanelOpen).toHaveBeenCalledWith({
      pageId: 'ide',
      context: { type: 'file', path: '/tmp/out/report.html' },
    })
  })

  it('folds a group to its brief and remembers it', async () => {
    const main = chat('main', {
      messages: [say('see https://example.com/a and https://docs.rs/b')],
    })
    let view = await render(main)
    const header = () =>
      view.querySelector(
        'section[aria-label="Links"] button[aria-expanded]',
      ) as HTMLButtonElement
    expect(header().getAttribute('aria-expanded')).toBe('true')
    act(() => header().click())
    expect(header().getAttribute('aria-expanded')).toBe('false')
    expect(header().textContent).toContain('example.com · docs.rs')
    expect(view.querySelector('section[aria-label="Links"] a')).toBeNull()
    expect(byText('https://example.com/a')).toBeUndefined()

    act(() => root?.unmount())
    container?.remove()
    view = await render(main)
    expect(header().getAttribute('aria-expanded')).toBe('false')
    act(() => header().click())
    expect(header().getAttribute('aria-expanded')).toBe('true')
  })

  describe('sections', () => {
    const labels = (view: HTMLElement) =>
      [...view.querySelectorAll('section[data-reorder-item]')]
        .filter((section) => !(section as HTMLElement).hidden)
        .map((section) => section.getAttribute('aria-label'))
    const withLinks = chat('main', {
      messages: [say('see https://example.com/a')],
    })

    it('follows the order kept in this browser and leaves hidden ones out', async () => {
      window.localStorage.setItem(
        'iii-context-order',
        JSON.stringify(['links', 'project']),
      )
      expect(labels(await render(withLinks))).toEqual([
        'Links',
        'Tracking',
        'Project',
      ])

      act(() => root?.unmount())
      container?.remove()
      resetFoldedGroups()
      window.localStorage.setItem(
        'iii-context-hidden',
        JSON.stringify(['project']),
      )
      expect(labels(await render(withLinks))).toEqual(['Links', 'Tracking'])
    })

    it('moves a section with its handle and keeps the move', async () => {
      const view = await render(withLinks)
      // The common sections first, then the ADE's own (D11).
      expect(labels(view)).toEqual(['Links', 'Tracking', 'Project'])
      const handle = view.querySelector(
        'button[aria-label="Move Project"]',
      ) as HTMLButtonElement
      act(() => {
        handle.dispatchEvent(
          new KeyboardEvent('keydown', { key: 'ArrowUp', bubbles: true }),
        )
      })
      expect(labels(view)).toEqual(['Links', 'Project', 'Tracking'])
      const kept: string[] = JSON.parse(
        window.localStorage.getItem('iii-context-order') ?? '[]',
      )
      expect(kept.indexOf('project')).toBeLessThan(kept.indexOf('tracking'))
    })

    it("places a worker's section by its order among the panel's own", async () => {
      const dispose = registerExtContextSection({
        id: 'flow-runs',
        title: 'Flow runs',
        // Between Links (400) and Attachments (500).
        order: 450,
        scope: 'flow',
        path: 'flow/ui.js',
        render: () => <p>runs</p>,
      })
      try {
        const view = await render(withLinks)
        expect(labels(view)).toEqual([
          'Links',
          'Flow runs',
          'Tracking',
          'Project',
        ])
      } finally {
        dispose()
      }
    })

    it("shows a worker's section with its summary, folded or empty", async () => {
      let report: (summary: ContextSectionSummary) => void = () => {}
      let open: boolean | undefined
      const dispose = registerExtContextSection({
        id: 'sentinel-errors',
        title: 'Sentinel errors',
        order: 50,
        scope: 'sentinel',
        path: 'sentinel/ui.js',
        render: (props) => {
          report = props.setSummary
          open = props.open
          return <p>errors of {props.sessionId}</p>
        },
      })
      try {
        const view = await render(withLinks)
        expect(labels(view)).toEqual([
          'Sentinel errors',
          'Links',
          'Tracking',
          'Project',
        ])
        const section = () =>
          view.querySelector(
            'section[aria-label="Sentinel errors"]',
          ) as HTMLElement
        const header = () =>
          section().querySelector('button[aria-expanded]') as HTMLButtonElement
        expect(header().textContent).toContain('sentinel')
        expect(section().textContent).toContain('errors of main')
        expect(open).toBe(true)

        act(() =>
          report({
            // A count the brief does not spell, so only the badge can show it.
            count: 9,
            brief: '2 new errors',
            tone: 'alert',
            live: '1 running',
          }),
        )
        expect(header().textContent).toContain('1 running')
        act(() => header().click())
        // Folded, the body stays mounted so its summary keeps up.
        expect(open).toBe(false)
        expect(header().textContent).toContain('2 new errors')
        expect(header().textContent).toContain('9')
        expect(header().textContent).toContain('1 running')
        expect(header().querySelector('.pulse-dot')).not.toBeNull()
        expect(section().textContent).toContain('errors of main')

        act(() => report({ empty: true }))
        expect(section().hidden).toBe(true)
        expect(labels(view)).toEqual(['Links', 'Tracking', 'Project'])
      } finally {
        dispose()
      }
    })

    describe('that shows some of the observers', () => {
      const observers: SessionObserverInfo[] = [
        {
          id: 'tick',
          functionId: 'cron::on-tick',
          label: 'Look at the build',
          args: { expression: '0 0 * * * *' },
          delivery: { kind: 'notify' },
        },
        {
          id: 'state',
          functionId: 'state::on-changed',
          label: 'Watch the orders',
          delivery: { kind: 'notify' },
        },
      ]
      let given: ContextSectionProps | undefined
      const register = (render?: (props: ContextSectionProps) => ReactNode) =>
        registerExtContextSection({
          id: 'cron-schedules',
          title: 'Schedules',
          order: 860,
          observes: ['cron::on-tick'],
          scope: 'cron',
          path: 'cron/page.js',
          render: (props) => {
            given = props
            return render?.(props) ?? <p>schedules</p>
          },
        })
      const own = (view: HTMLElement) =>
        [...view.querySelectorAll('[data-observer-row]')].map(
          (row) => row.textContent ?? '',
        )

      it('leaves them out of Observers while the section says it draws them', async () => {
        const dispose = register()
        try {
          const view = await render(chat('main'), { observers })
          expect(given?.observers).toEqual([
            {
              id: 'tick',
              functionId: 'cron::on-tick',
              label: expect.any(String),
              args: { expression: '0 0 * * * *' },
              ended: false,
              removable: true,
              events: 0,
            },
          ])
          // Not said yet: nothing may be missing from both.
          expect(own(view)).toHaveLength(2)

          act(() => given?.setSummary({ count: 1, observers: true }))
          expect(own(view)).toHaveLength(1)
          expect(own(view)[0]).toContain('Watch the orders')

          act(() => given?.setSummary({}))
          expect(own(view)).toHaveLength(2)
        } finally {
          dispose()
        }
      })

      it('has them back when the section is hidden or its worker leaves', async () => {
        const dispose = register()
        const view = await render(chat('main'), { observers })
        act(() => given?.setSummary({ observers: true }))
        expect(own(view)).toHaveLength(1)
        act(() => setSectionHidden('cron-schedules', true))
        expect(own(view)).toHaveLength(2)
        act(() => setSectionHidden('cron-schedules', false))
        act(() => given?.setSummary({ observers: true }))
        expect(own(view)).toHaveLength(1)
        act(() => dispose())
        expect(own(view)).toHaveLength(2)
      })

      it('has them back when the section crashes', async () => {
        const error = vi.spyOn(console, 'error').mockImplementation(() => {})
        let crash: () => void = () => {}
        const dispose = registerExtContextSection({
          id: 'cron-schedules',
          title: 'Schedules',
          observes: ['cron::on-tick'],
          scope: 'cron',
          path: 'cron/page.js',
          render: scopedContextSection('cron', 'cron/page.js', (props) => {
            const [crashed, setCrashed] = useState(false)
            crash = () => setCrashed(true)
            given = props
            if (crashed) throw new Error('boom')
            return <p>schedules</p>
          }),
        })
        try {
          const view = await render(chat('main'), { observers })
          act(() => given?.setSummary({ observers: true }))
          expect(own(view)).toHaveLength(1)
          act(() => crash())
          expect(view.textContent).toContain('extension crashed')
          expect(own(view)).toHaveLength(2)
        } finally {
          dispose()
          error.mockRestore()
        }
      })

      it("opens and removes one in the panel's own dialogs", async () => {
        const dispose = register()
        try {
          await render(chat('main'), { observers })
          act(() => given?.setSummary({ observers: true }))
          await act(async () => given?.openObserver?.('tick'))
          expect(document.querySelector('[role="dialog"]')).not.toBeNull()
          await act(async () => given?.removeObserver?.('tick'))
          // It asks first.
          expect(document.body.textContent).toContain('Remove this observer?')
          expect(mocks.unregister).not.toHaveBeenCalled()
        } finally {
          dispose()
        }
      })

      it('gives a section that asks for none nothing', async () => {
        const dispose = registerExtContextSection({
          id: 'flow-runs',
          title: 'Flow runs',
          scope: 'flow',
          path: 'flow/ui.js',
          render: (props) => {
            given = props
            return <p>runs</p>
          },
        })
        try {
          const view = await render(chat('main'), { observers })
          expect(given?.observers).toBeUndefined()
          act(() => given?.setSummary({ observers: true }))
          expect(own(view)).toHaveLength(2)
        } finally {
          dispose()
        }
      })
    })

    it("keeps the panel's own sections from a worker's id", async () => {
      const warn = vi.spyOn(console, 'warn').mockImplementation(() => {})
      const dispose = registerExtContextSection({
        id: 'project',
        title: 'Not the project',
        scope: 'rogue',
        path: 'rogue/ui.js',
        render: () => <p>rogue body</p>,
      })
      try {
        const view = await render(withLinks)
        expect(labels(view)).toEqual(['Links', 'Tracking', 'Project'])
        expect(view.textContent).not.toContain('rogue body')
        expect(warn).toHaveBeenCalled()
      } finally {
        dispose()
        warn.mockRestore()
      }
    })

    it('starts a replaced worker section afresh', async () => {
      const section = (render: (props: ContextSectionProps) => ReactNode) => ({
        id: 'sentinel-errors',
        title: 'Sentinel',
        scope: 'sentinel',
        path: 'sentinel/ui.js',
        render,
      })
      let report: (summary: ContextSectionSummary) => void = () => {}
      const disposeOld = registerExtContextSection(
        section(({ setSummary }) => {
          report = setSummary
          return <p>old body</p>
        }),
      )
      const view = await render(withLinks)
      const header = () =>
        view.querySelector(
          'section[aria-label="Sentinel"] button[aria-expanded]',
        )
      // The worker's name reads as the title: it is not said twice.
      expect(header()?.textContent).not.toContain('sentinel')
      act(() => report({ count: 7 }))
      const count = () => header()?.textContent?.includes('7')
      expect(count()).toBe(true)
      // A hot reload registers the new script, then disposes the old one.
      const disposeNew = registerExtContextSection(
        section(() => <p>new body</p>),
      )
      act(() => disposeOld())
      expect(view.textContent).toContain('new body')
      expect(count()).toBe(false)
      disposeNew()
    })
  })

  describe('pull request actions', () => {
    const open = async () => {
      const view = await render(chat('main', { workingDir: '/work/repo' }))
      const trigger = view.querySelector(
        'button[aria-label="Actions for o/r#9"]',
      ) as HTMLButtonElement
      await act(async () => {
        // A Base UI menu trigger opens on the click (jsdom has no pointer
        // type for the mousedown path).
        trigger.click()
      })
      return view
    }
    const item = (name: string) =>
      [...document.querySelectorAll('[role^="menuitem"]')].find((el) =>
        el.textContent?.startsWith(name),
      ) as HTMLElement | undefined
    const ghCalls = () =>
      mocks.call.mock.calls
        .filter(([fn]) => fn === 'github::exec')
        .map(([, payload]) => (payload.args as string[]).join(' '))

    it('shows counts and failing checks, and offers the actions', async () => {
      const view = await open()
      const row = view.querySelector(
        'section[aria-label="Pull requests and issues"]',
      )
      expect(row?.textContent).toContain('+447')
      expect(row?.textContent).toContain('−50')
      expect(row?.textContent).toContain('1 failing')
      expect(
        [...document.querySelectorAll('[role^="menuitem"]')].map(
          (el) => el.textContent,
        ),
      ).toEqual([
        'Open on GitHub',
        'Copy link',
        'View changes',
        'Auto-fix',
        'Merge when ready',
        'Convert to draft',
        'Dismiss',
      ])
      // The two settings show their box even while off.
      for (const label of ['Auto-fix', 'Merge when ready']) {
        expect(item(label)?.getAttribute('role')).toBe('menuitemcheckbox')
        expect(item(label)?.getAttribute('aria-checked')).toBe('false')
        expect(
          item(label)?.querySelector('[data-menu-checkbox]'),
        ).not.toBeNull()
      }
    })

    it('counts running checks, and reads them again until they end', async () => {
      const buckets = (pending: number) =>
        Array.from({ length: 22 }, (_, i) => ({
          bucket: i < pending ? 'pending' : 'pass',
        }))
      let checks: { bucket: string }[] | null = [
        ...buckets(9),
        { bucket: 'skipping' },
      ]
      mocks.call.mockImplementation((fn: string, payload) =>
        fn === 'github::exec' && payload.args[1] === 'checks'
          ? Promise.resolve({
              value: {
                exit_code: 8,
                stdout: checks ? JSON.stringify(checks) : '',
                stderr: '',
              },
            })
          : respond(fn, payload),
      )
      const timers = vi.spyOn(window, 'setInterval')
      const view = await render(chat('main', { workingDir: '/work/repo' }))
      const section = view.querySelector(
        'section[aria-label="Pull requests and issues"]',
      )
      expect(section?.textContent).toContain('9 of 22 running')
      expect(
        view.querySelector('[aria-label$="checks: 9 of 22 running"]'),
      ).not.toBeNull()

      const tick = async () => {
        const live = timers.mock.calls
          .filter(([, every]) => every === LIVE_CHECKS_MS)
          .at(-1)?.[0] as () => void
        await act(async () => {
          live()
          await new Promise((resolve) => setTimeout(resolve, 0))
        })
      }
      checks = buckets(3)
      await tick()
      expect(section?.textContent).toContain('3 of 22 running')
      expect(ghCalls().filter((c) => c.startsWith('pr list'))).toHaveLength(1)

      // `gh` stops answering: the count stays, and no longer looks live.
      expect(section?.querySelector('.pulse-dot')).not.toBeNull()
      checks = null
      for (let i = 0; i < MISSED_READS; i++) await tick()
      expect(section?.textContent).toContain('last known: 3 of 22 running')
      expect(section?.querySelector('.pulse-dot')).toBeNull()

      checks = buckets(0)
      for (let i = 0; i < SLOW_ROUND; i++) await tick()
      await tick()
      expect(section?.textContent).toContain('22 passed')
      // It may have merged by itself: the pull request is read once more.
      await act(async () => {
        await new Promise((resolve) => setTimeout(resolve, 0))
      })
      expect(ghCalls().filter((c) => c.startsWith('pr list'))).toHaveLength(2)
      timers.mockRestore()
    })

    it('turns merge when ready on with gh and reads the PR again', async () => {
      await open()
      await act(async () => item('Merge when ready')?.click())
      await act(async () => {
        await new Promise((resolve) => setTimeout(resolve, 0))
      })
      expect(ghCalls()).toContain('pr merge 9 -R o/r --auto --squash')
      expect(ghCalls().filter((c) => c.startsWith('pr list'))).toHaveLength(2)
    })

    it('dismisses a PR', async () => {
      await open()
      await act(async () => item('Dismiss')?.click())
      expect(mocks.dismiss).toHaveBeenCalledWith('o/r#9')
    })

    it('starts auto-fix from where the PR stands, without the github worker', async () => {
      mocks.call.mockImplementation((fn: string, payload) =>
        fn === 'shell::exec' && payload.command === 'gh'
          ? respond('github::exec', payload).then(
              (r) => (r as { value: unknown }).value,
            )
          : respond(fn, payload),
      )
      const view = await render(chat('main', { workingDir: '/work/repo' }), {
        githubAvailable: false,
      })
      const trigger = view.querySelector(
        'button[aria-label="Actions for o/r#9"]',
      ) as HTMLButtonElement
      await act(async () => {
        // A Base UI menu trigger opens on the click (jsdom has no pointer
        // type for the mousedown path).
        trigger.click()
      })
      expect(item('Auto-fix')?.getAttribute('data-disabled')).toBeNull()
      await act(async () => item('Auto-fix')?.click())
      await act(async () => {
        await new Promise((resolve) => setTimeout(resolve, 0))
      })
      // Failures already there count as news; old reviews do not.
      expect(mocks.autoFix).toHaveBeenCalledWith('o/r#9', {
        url: 'https://github.com/o/r/pull/9',
        failing: [],
        reviews: 1,
        conflict: false,
        reports: 0,
      })
    })

    it('shows auto-fix on from the session and turns it off', async () => {
      const view = await render(
        chat('main', {
          workingDir: '/work/repo',
          sessionMetadata: {
            context_autofix: {
              'o/r#9': {
                url: 'https://github.com/o/r/pull/9',
                failing: [],
                reviews: 0,
                conflict: false,
                reports: 0,
              },
            },
          },
        }),
      )
      const trigger = view.querySelector(
        'button[aria-label="Actions for o/r#9"]',
      ) as HTMLButtonElement
      await act(async () => {
        // A Base UI menu trigger opens on the click (jsdom has no pointer
        // type for the mousedown path).
        trigger.click()
      })
      expect(item('Auto-fix')?.getAttribute('aria-checked')).toBe('true')
      await act(async () => item('Auto-fix')?.click())
      expect(mocks.autoFix).toHaveBeenCalledWith('o/r#9', null)
    })

    it('offers to create a PR for a branch with work and none of its own', async () => {
      mocks.call.mockImplementation((fn: string, payload) =>
        fn === 'github::exec'
          ? Promise.resolve({
              value: { exit_code: 0, stdout: '[]', stderr: '' },
            })
          : respond(fn, payload),
      )
      const view = await render(chat('main', { workingDir: '/work/repo' }))
      const create = [...view.querySelectorAll('button')].find((el) =>
        el.textContent?.startsWith('Create pull request'),
      )
      expect(create).toBeDefined()
      act(() => create?.click())
      expect(mocks.askAgent).toHaveBeenCalledWith(
        expect.stringContaining('open a pull request'),
        false,
      )
    })

    it('offers no PR creation when the branch could not be read', async () => {
      mocks.call.mockImplementation((fn: string, payload) =>
        fn === 'github::exec'
          ? Promise.resolve({
              value: { exit_code: 4, stdout: '', stderr: 'gh auth login' },
            })
          : respond(fn, payload),
      )
      const view = await render(chat('main', { workingDir: '/work/repo' }))
      expect(view.textContent).not.toContain('Create pull request')
    })

    it('offers no PR creation while the branch has an open one', async () => {
      const view = await render(chat('main', { workingDir: '/work/repo' }))
      expect(view.textContent).not.toContain('Create pull request')
    })
  })

  describe('tickets', () => {
    const worked: Message[] = [
      {
        id: 'f1',
        role: 'function-call',
        functionId: 'kanban::ticket::move',
        input: { id: 'KAN-141', status: 'in_review' },
        output: { key: 'KAN-141' },
        createdAt: Date.now() - 12 * 60_000,
      },
      say('Done with KAN-141; KAN-117 stays as is, and UTF-8 is fine.'),
    ]

    it('lists worked tickets first and opens one in a Kanban pane', async () => {
      const view = await render(chat('main', { messages: worked }), {
        kanbanAvailable: true,
      })
      const section = view.querySelector('section[aria-label="Tickets"]')
      expect(section?.textContent).toContain('Filters by label')
      expect(section?.textContent).toContain('moved here 12m ago')
      expect(section?.textContent).toContain('mentioned')
      expect(section?.textContent).not.toContain('UTF-8')
      const rows = [
        ...(section?.querySelectorAll('button[aria-label^="Open"]') ?? []),
      ]
      expect(rows.map((row) => row.getAttribute('aria-label'))).toEqual([
        'Open KAN-141 Filters by label in a new panel (In review, high priority)',
        'Open KAN-117 Empty board in a new panel (Done)',
      ])
      expect(
        section?.querySelector('[aria-label="High priority"]'),
      ).not.toBeNull()
      act(() => (rows[0] as HTMLButtonElement).click())
      expect(mocks.requestPanelOpen).toHaveBeenCalledWith({
        pageId: 'kanban-ticket',
        context: { id: 'KAN-141' },
      })
    })

    it('shows nothing without the kanban worker or a ticket the board knows', async () => {
      let view = await render(chat('main', { messages: worked }))
      expect(view.querySelector('section[aria-label="Tickets"]')).toBeNull()
      act(() => root?.unmount())
      container?.remove()
      view = await render(
        chat('main', { messages: [say('UTF-8 and ISO-8601')] }),
        {
          kanbanAvailable: true,
        },
      )
      expect(view.querySelector('section[aria-label="Tickets"]')).toBeNull()
    })

    it('holds a skeleton while the board is read, only for a kanban call', async () => {
      mocks.call.mockImplementation((fn: string, payload) =>
        fn.startsWith('kanban::')
          ? new Promise(() => {})
          : respond(fn, payload),
      )
      let view = await render(chat('main', { messages: worked }), {
        kanbanAvailable: true,
      })
      expect(
        view.querySelector('section[aria-label="Tickets"] [aria-hidden]'),
      ).not.toBeNull()
      act(() => root?.unmount())
      container?.remove()
      view = await render(chat('main', { messages: [say('see KAN-117')] }), {
        kanbanAvailable: true,
      })
      expect(view.querySelector('section[aria-label="Tickets"]')).toBeNull()
    })
  })

  describe('checklists', () => {
    // Newest first, as the read hands them over.
    const lists = (n: number): FinishedChecklist[] =>
      Array.from({ length: n }, (_, i) => ({
        finishedAt: Date.now() - i * 60_000,
        items:
          i === 0
            ? [
                { label: 'Redraw grids', status: 'completed', group: 'Rework' },
                {
                  label: 'Run the build',
                  status: 'completed',
                  group: 'Verify',
                  detail: '212 tests pass',
                },
              ]
            : [{ label: `List ${i + 1}`, status: 'completed' }],
      }))
    const section = (view: HTMLElement) =>
      view.querySelector('section[aria-label="Checklists"]') as HTMLElement
    // A list's row: a fold button with a second line (`N steps · when`).
    const rows = (view: HTMLElement) =>
      [...section(view).querySelectorAll('button[aria-expanded]')].filter((b) =>
        / steps? · /.test(b.textContent ?? ''),
      ) as HTMLButtonElement[]

    it('is left out with no finished list', async () => {
      const view = await render(chat('main'), { finishedChecklists: [] })
      expect(section(view)).toBeNull()
    })

    it('lists the finished lists newest first, the newest unfolded', async () => {
      const view = await render(chat('main'), {
        finishedChecklists: lists(3),
      })
      const header = section(view).querySelector(
        'button[aria-expanded]',
      ) as HTMLButtonElement
      expect(header.textContent).toBe('Checklists3')
      const found = rows(view)
      expect(found.map((b) => b.textContent)).toEqual([
        'Rework · Verify2 steps · just now',
        'List 21 step · 1m ago',
        'List 31 step · 2m ago',
      ])
      expect(found.map((b) => b.getAttribute('aria-expanded'))).toEqual([
        'true',
        'false',
        'false',
      ])
      // Only the newest list's steps are out, with every detail.
      expect(
        [...section(view).querySelectorAll('li')].map((li) => li.textContent),
      ).toEqual([
        'CompletedRedraw grids',
        'CompletedRun the build212 tests pass',
      ])
      expect(section(view).textContent).toContain('1/1')
    })

    it('folds and unfolds a list with its row', async () => {
      const view = await render(chat('main'), {
        finishedChecklists: lists(2),
      })
      act(() => rows(view)[0]?.click())
      expect(rows(view)[0]?.getAttribute('aria-expanded')).toBe('false')
      expect(section(view).textContent).not.toContain('Redraw grids')
      act(() => rows(view)[1]?.click())
      expect(rows(view)[1]?.getAttribute('aria-expanded')).toBe('true')
      expect(section(view).querySelectorAll('li')).toHaveLength(1)
      act(() => rows(view)[0]?.click())
      expect(section(view).textContent).toContain('Redraw grids')
    })

    it('shows five lists and keeps the rest behind Show more', async () => {
      const view = await render(chat('main'), {
        finishedChecklists: lists(7),
      })
      expect(rows(view)).toHaveLength(5)
      expect(view.textContent).not.toContain('List 6')
      act(() => byText('Show 2 more')?.click())
      expect(rows(view)).toHaveLength(7)
      expect(view.textContent).toContain('List 6')
    })

    it('names the newest list when folded', async () => {
      const view = await render(chat('main'), {
        finishedChecklists: lists(2),
      })
      const header = section(view).querySelector(
        'button[aria-expanded]',
      ) as HTMLButtonElement
      act(() => header.click())
      expect(header.getAttribute('aria-expanded')).toBe('false')
      expect(header.textContent).toBe('ChecklistsRework · Verify2')
    })

    it('comes first in a stored order that predates it', async () => {
      window.localStorage.setItem(
        'iii-context-order',
        JSON.stringify(['project', 'tracking']),
      )
      const view = await render(chat('main'), {
        finishedChecklists: lists(1),
      })
      expect(
        [...view.querySelectorAll('section[data-reorder-item]')].map((el) =>
          el.getAttribute('aria-label'),
        ),
      ).toEqual(['Checklists', 'Project', 'Tracking'])
    })

    it('counts toward the pane and gets its phone chip', async () => {
      const view = await render(chat('main'), {
        finishedChecklists: lists(2),
        phone: true,
      })
      expect(view.textContent).not.toContain('Nothing gathered yet')
      const chips = [...view.querySelectorAll('[role="toolbar"] button')].map(
        (b) => b.textContent,
      )
      expect(chips).toEqual(['All', 'Lists2'])
    })

    it('falls back to All when the pressed chip’s section empties', async () => {
      const main = chat('main', {
        messages: [say('see https://example.com/a')],
      })
      const view = await render(main, {
        finishedChecklists: lists(1),
        phone: true,
      })
      const toolbar = () =>
        view.querySelector('[role="toolbar"]') as HTMLElement
      act(() =>
        (
          toolbar().querySelector(
            '[data-context-chip="checklists"]',
          ) as HTMLButtonElement
        ).click(),
      )
      expect(toolbar().dataset.contextFilter).toBe('checklists')
      expect(view.querySelector('section[aria-label="Links"]')).toBeNull()
      // Another chat: its lists are not read yet.
      await render(main, {
        finishedChecklists: [],
        phone: true,
        rerender: true,
      })
      expect(toolbar().dataset.contextFilter).toBe('all')
      expect(view.querySelector('section[aria-label="Links"]')).not.toBeNull()
    })
  })

  it('asks for a folder when the chat has none', async () => {
    const view = await render(chat('main'))
    expect(view.textContent).toContain('No folder')
    expect(mocks.call).toHaveBeenCalledExactlyOnceWith('ade::context::list', {
      session_id: 'main',
    })
  })
})
