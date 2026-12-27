// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatProject } from '@/lib/backend/projects'
import type { Conversation } from '@/types/chat'
import { ConversationSidebar } from './ConversationSidebar'

function conversation(
  id: string,
  updatedAt: number,
  extra: Partial<Conversation> = {},
): Conversation {
  return {
    id,
    title: id,
    model: null,
    messages: [],
    hydrated: true,
    createdAt: 1,
    updatedAt,
    ...extra,
  }
}

const acme: ChatProject = {
  id: 'prj_acme',
  name: 'acme-web',
  color: 'teal',
  folders: [
    '/home/u/work/acme/web',
    '/home/u/work/acme/api',
    '/home/u/work/acme/infra',
  ],
  created_at_ms: 0,
  updated_at_ms: 0,
}
const mobile: ChatProject = {
  id: 'prj_mobile',
  name: 'mobile',
  color: 'rose',
  folders: ['/home/u/work/mobile'],
  created_at_ms: 0,
  updated_at_ms: 0,
}

const list: Conversation[] = [
  conversation('Webhook retries', 50, {
    projectId: 'prj_acme',
    workingDir: '/home/u/work/acme/web',
    description: 'Backoff with jitter for failed deliveries, then a PR',
    descriptionBy: 'agent',
  }),
  conversation('Flaky e2e on CI', 40, {
    projectId: 'prj_acme',
    workingDir: '/home/u/work/acme/web',
  }),
  conversation('Checkout copy pass', 30, { projectId: 'prj_acme' }),
  conversation('Fourth', 20, { projectId: 'prj_acme' }),
  conversation('Regex for log lines', 10, { workingDir: '/home/u/scratch' }),
]

function render(
  props: Partial<Parameters<typeof ConversationSidebar>[0]> = {},
) {
  return renderToStaticMarkup(
    <TooltipProvider>
      <ConversationSidebar
        conversations={list}
        activeId={null}
        onSelect={vi.fn()}
        onRename={vi.fn()}
        onRemove={vi.fn()}
        chatProjects={[acme, mobile]}
        onNewProject={vi.fn()}
        {...props}
      />
    </TooltipProvider>,
  )
}

afterEach(() => window.localStorage.clear())

describe('the list grouped by project (§1.3.1)', () => {
  it('groups by project by default, newest project first and No project last', () => {
    const html = render()
    const order = ['acme-web', 'mobile', 'No project'].map((name) =>
      html.indexOf(`>${name}<`),
    )
    expect(order.every((at) => at >= 0)).toBe(true)
    expect(order).toEqual([...order].sort((a, b) => a - b))
  })

  it('heads a project with its coloured folder and name; the folders are in its hover card', () => {
    const html = render()
    expect(html).toContain('data-project-color="teal"')
    expect(html).toContain('--folder-top:var(--color-project-teal-top)')
    // The name gets the row's width: no "3 folders" beside it.
    expect(html).not.toContain('3 folders')
    // The folders show on hover, in a card, not in the list.
    expect(html).not.toContain('~/work/acme/web')
  })

  it('shows the 3 newest roots, then "1 more"', () => {
    const html = render()
    expect(html).toContain('aria-label="open Checkout copy pass"')
    expect(html).not.toContain('aria-label="open Fourth"')
    expect(html).toContain('1 more')
  })

  it('keeps an empty project with "No conversations yet"', () => {
    expect(render()).toContain('No conversations yet')
  })

  it('keeps every chat row to one line: no description or status', () => {
    const html = render()
    expect(html).toContain('Webhook retries')
    expect(html).not.toContain(
      'Backoff with jitter for failed deliveries, then a PR',
    )
    expect(html).not.toContain('data-kind=')
  })

  it('shows folders on hover, never as a line in the list', () => {
    const html = render({ defaultFolder: '/home/u/stack' })
    expect(html).not.toContain('data-project-folders')
    // Under No project, only a chat with a folder of its own gets a card.
    expect(html.match(/data-chat-folder=""/g)).toHaveLength(1)
    expect(html).not.toContain('~/scratch')
    // The launch folder is no folder of its own.
    const atLaunch = render({ defaultFolder: '/home/u/scratch' })
    expect(atLaunch).not.toContain('data-chat-folder')
  })

  it('puts New project next to New chat', () => {
    const html = render({ onCreate: vi.fn() })
    expect(html.indexOf('New project')).toBeGreaterThan(
      html.indexOf('New chat'),
    )
  })

  it('keeps the folder grouping and one-line rows on an engine without projects', () => {
    window.localStorage.setItem('iii-chat-grouping-chosen', '1')
    window.localStorage.setItem(
      'iii-chat-list-view',
      JSON.stringify({
        kinds: ['user'],
        grouping: 'project',
        sort: 'activity',
      }),
    )
    const html = render({ chatProjects: undefined })
    expect(html).not.toContain('New project')
    expect(html).not.toContain('No conversations yet')
    expect(html).toContain('No project')
    expect(html).not.toContain('data-kind="folder"')
  })
})

describe('Turn into project (a chat without a project)', () => {
  /** The items in the menu of the chat `title`. */
  async function menuOf(
    title: string,
    props: Partial<Parameters<typeof ConversationSidebar>[0]> = {},
  ) {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    const container = document.body.appendChild(document.createElement('div'))
    const root = createRoot(container)
    const onTurnIntoProject = vi.fn()
    await act(async () =>
      root.render(
        <TooltipProvider>
          <ConversationSidebar
            conversations={list}
            activeId={null}
            onSelect={vi.fn()}
            onRename={vi.fn()}
            onRemove={vi.fn()}
            chatProjects={[acme, mobile]}
            sharedFolders={['/home/u/stack']}
            onTurnIntoProject={onTurnIntoProject}
            {...props}
          />
        </TooltipProvider>,
      ),
    )
    const trigger = container.querySelector<HTMLElement>(
      `[aria-label="more actions for ${title}"]`,
    )
    await act(async () => trigger?.click())
    const item = [
      ...document.querySelectorAll<HTMLElement>(
        '[data-slot="dropdown-menu-item"]',
      ),
    ].find((el) => el.textContent?.trim() === 'Turn into project')
    await act(async () => item?.click())
    await act(async () => root.unmount())
    container.remove()
    vi.unstubAllGlobals()
    return { found: trigger !== null, clicked: onTurnIntoProject.mock.calls }
  }
  const view = (grouping: string) =>
    window.localStorage.setItem(
      'iii-chat-list-view',
      JSON.stringify({ kinds: ['user'], grouping, sort: 'activity' }),
    )

  it('is in the menu however the list is grouped', async () => {
    window.localStorage.setItem('iii-chat-grouping-chosen', '1')
    for (const grouping of ['project', 'date', 'none']) {
      view(grouping)
      expect(await menuOf('Regex for log lines'), grouping).toEqual({
        found: true,
        clicked: [['Regex for log lines']],
      })
    }
  })

  it('makes the first project as well', async () => {
    const { clicked } = await menuOf('Regex for log lines', {
      chatProjects: [],
    })
    expect(clicked).toEqual([['Regex for log lines']])
  })

  it('is not there for a chat in a project, nor in the shared folder', async () => {
    const none = { found: true, clicked: [] }
    expect(await menuOf('Flaky e2e on CI')).toEqual(none)
    expect(
      await menuOf('Regex for log lines', {
        sharedFolders: ['/home/u/scratch'],
      }),
    ).toEqual(none)
    expect(
      await menuOf('Regex for log lines', { sharedFolders: null }),
    ).toEqual(none)
  })
})
