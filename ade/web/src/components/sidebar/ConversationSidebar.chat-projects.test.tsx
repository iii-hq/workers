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
  }),
  conversation('Flaky e2e on CI', 40, {
    projectId: 'prj_acme',
    workingDir: '/home/u/work/acme/web',
  }),
  conversation('Checkout copy pass', 30, { projectId: 'prj_acme' }),
  conversation('Fourth', 20, { projectId: 'prj_acme' }),
  conversation('Regex for log lines', 10, { workingDir: '/home/u/scratch' }),
]

type Props = Partial<Parameters<typeof ConversationSidebar>[0]>

function sidebar(props: Props) {
  return (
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
    </TooltipProvider>
  )
}

const render = (props: Props = {}) => renderToStaticMarkup(sidebar(props))

/** On a page: a list reads what the browser keeps as it opens. */
async function open(props: Props) {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const host = document.createElement('div')
  const root = createRoot(host)
  await act(async () => root.render(sidebar(props)))
  const html = host.innerHTML
  await act(async () => root.unmount())
  vi.unstubAllGlobals()
  return html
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

  it('shows the 3 newest roots, then "2 more", but no "1 more" for a single one', () => {
    const html = render({
      conversations: [
        ...list,
        conversation('Fifth', 15, { projectId: 'prj_acme' }),
      ],
    })
    expect(html).toContain('aria-label="open Checkout copy pass"')
    expect(html).not.toContain('aria-label="open Fourth"')
    expect(html).toContain('2 more')
    expect(render()).toContain('aria-label="open Fourth"')
    expect(render()).not.toContain('1 more')
  })

  it('offers "Show less" only where folding hides something', () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    const five = [...list, conversation('Fifth', 15, { projectId: 'prj_acme' })]
    const host = document.body.appendChild(document.createElement('div'))
    const root = createRoot(host)
    const open = (activeId: string) =>
      act(() =>
        root.render(
          <TooltipProvider>
            <ConversationSidebar
              conversations={five}
              activeId={activeId}
              onSelect={vi.fn()}
              onRename={vi.fn()}
              onRemove={vi.fn()}
              chatProjects={[acme]}
            />
          </TooltipProvider>,
        ),
      )
    const line = (text: string) =>
      [...host.querySelectorAll('button')].find((button) =>
        button.textContent?.includes(text),
      )
    open('Webhook retries')
    act(() => line('2 more')?.click())
    expect(host.innerHTML).toContain('aria-label="open Fifth"')
    expect(line('Show less')).toBeDefined()
    // The open chat always shows, so only one would be left to hide.
    open('Fifth')
    expect(line('Show less')).toBeUndefined()
    act(() => root.unmount())
    host.remove()
    vi.unstubAllGlobals()
  })

  it('keeps an empty project with "No conversations yet"', () => {
    expect(render()).toContain('No conversations yet')
  })

  it('shows the chat title without a kind tag', () => {
    const html = render()
    expect(html).toContain('Webhook retries')
    expect(html).not.toContain('data-kind=')
  })

  it('names the folder of a chat without a project, but not the launch folder', () => {
    const html = render({ defaultFolder: '/home/u/stack' })
    expect(html).not.toContain('data-project-folders')
    expect(html).toContain('in scratch"')
    // The whole path is for the hover card.
    expect(html).not.toContain('~/scratch')
    expect(render({ defaultFolder: '/home/u/scratch' })).not.toContain(
      'in scratch"',
    )
  })

  it('puts New project next to New chat', () => {
    const html = render({ onCreate: vi.fn() })
    expect(html.indexOf('New project')).toBeGreaterThan(
      html.indexOf('New chat'),
    )
  })

  it('keeps the folder grouping and one-line rows on an engine without projects', async () => {
    window.localStorage.setItem('iii-chat-grouping-chosen', '1')
    window.localStorage.setItem(
      'iii-chat-list-view',
      JSON.stringify({
        kinds: ['user'],
        grouping: 'project',
        sort: 'activity',
      }),
    )
    const html = await open({ chatProjects: undefined })
    expect(html).not.toContain('New project')
    expect(html).not.toContain('No conversations yet')
    expect(html).toContain('No project')
    expect(html).not.toContain('data-kind="folder"')
  })
})
