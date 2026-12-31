// @vitest-environment jsdom
import { act, useLayoutEffect } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import {
  isInBar,
  OWN_BUTTON,
  rememberedMessageBar,
  rememberMessageBar,
} from '@/lib/message-bar'
import type { ComposerControlProps } from '@/types/injectable-ui'
import type { AgentOptionsHandle } from '../agent-options/use-agent-options'
import { Composer } from '../Composer'
import { RichComposerFromProps } from './tiptap/like-classic/props.fixture'
import { composerControlNodes } from './worker-controls'

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => {
    throw new Error('no engine')
  },
}))

let root: Root
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  // A desktop: wide, and no phone.
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: query.includes('min-width'),
    addEventListener() {},
    removeEventListener() {},
  }))
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
  Object.assign(Range.prototype, {
    getClientRects: () => [],
    getBoundingClientRect: () => new DOMRect(),
  })
  rememberMessageBar({}, {})
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

/** Like the judge's: it says itself whether there is something to see. */
function Judge({ metadata, reportAtDefault }: ComposerControlProps) {
  const atDefault = metadata.choice === undefined
  useLayoutEffect(
    () => reportAtDefault?.(atDefault),
    [atDefault, reportAtDefault],
  )
  return <button type="button" aria-label="Decision model" />
}

/** A worker's control that is called like one of the console's buttons. */
function WorkersMemory() {
  return <button type="button" aria-label="A worker's memory" />
}

/** An agent with a mode of its own, such as Codex. */
const agentMode = (
  view: Partial<AgentOptionsHandle['view']>,
): AgentOptionsHandle => ({
  view: {
    rev: 1,
    options: [
      {
        id: 'mode',
        name: 'Mode',
        description: null,
        type: 'select',
        permission: true,
        value: 'ask',
        values: [{ value: 'ask', name: 'Ask', description: null }],
      },
    ],
    chosen: false,
    asks: true,
    autoAllow: false,
    ...view,
  },
  error: null,
  refresh: vi.fn(),
  pick: vi.fn(),
  reset: vi.fn(),
})

describe.each([
  ['the message box', Composer],
  ['the rich message box', RichComposerFromProps],
])('the buttons of %s', (_, Box) => {
  const render = (
    mode: 'manual' | 'full' = 'manual',
    bank: string | null = null,
    agentOptions: AgentOptionsHandle | null = null,
    workers = false,
  ) =>
    act(async () =>
      root.render(
        <TooltipProvider>
          <Box
            sessionId="one"
            model={null}
            modelOptions={[]}
            permissionMode={mode}
            thinkingLevel="default"
            agentOptions={agentOptions}
            showMemoryBank
            memoryBank={bank}
            onMemoryBankChange={vi.fn()}
            onModelChange={vi.fn()}
            onThinkingLevelChange={vi.fn()}
            onPermissionModeChange={vi.fn()}
            onSubmit={vi.fn()}
            agentPicker={(inMenu) =>
              !inMenu || inMenu.inBar ? (
                <button type="button" aria-label="Agent: Default" />
              ) : null
            }
            composerControls={
              composerControlNodes(
                [
                  {
                    id: 'judge-provider',
                    label: 'Decision model',
                    render: Judge,
                  },
                  ...(workers ? [{ id: 'memory', render: WorkersMemory }] : []),
                ],
                {
                  sessionId: 'one',
                  isStreaming: false,
                  metadata: {},
                  setMetadata() {},
                },
              ).footer
            }
          />
        </TooltipProvider>,
      ),
    )
  const toolbar = () =>
    document.querySelector<HTMLElement>('.composer-desktop-toolbar')
  const has = (part: string) => {
    const found = toolbar()?.querySelector(part)
    return Boolean(found && !found.closest('[hidden]'))
  }
  const parts = () => ({
    judge: has('[aria-label="Decision model"]'),
    agent: has('[aria-label="Agent: Default"]'),
    memory: has('[data-fold="memory"]'),
    permissions: has('[data-fold="permissions"]'),
  })
  const ALL = { judge: true, agent: true, memory: true, permissions: true }
  const NONE = { judge: false, agent: false, memory: false, permissions: false }
  const popup = () => document.querySelector('[role="dialog"]')

  it('all stand there until somebody takes one out', async () => {
    await render()
    expect(parts()).toEqual(ALL)
  })

  it('taken out they are gone, but for what is not at its default', async () => {
    await render()
    await act(async () =>
      rememberMessageBar(
        {
          'judge-provider': false,
          [OWN_BUTTON.agent]: false,
          [OWN_BUTTON.memory]: false,
          [OWN_BUTTON.permissions]: false,
        },
        {},
      ),
    )
    expect(parts()).toEqual(NONE)
    // Prevents: a chat that never asks, and nobody sees it.
    await render('full', 'work')
    expect(parts()).toEqual({ ...NONE, memory: true, permissions: true })
  })

  // Prevents: an agent that asks nothing, behind the "+".
  it.each([
    ['at its default, asking each time', {}, false],
    ['set for this chat', { chosen: true }, true],
    ['with every request allowed', { asks: false, autoAllow: true }, true],
    ['with edits allowed', { asks: false, autoAllow: 'edits' }, true],
  ] as const)("an agent's own mode, taken out, %s", async (_, view, shown) => {
    rememberMessageBar({ [OWN_BUTTON.mode]: false }, {})
    await render('manual', null, agentMode(view))
    expect(has('[data-fold="agent-options"]')).toBe(shown)
  })

  // Prevents: the console's Memory taken out, and a worker's control with it.
  it("a worker's control called memory goes in and out alone", async () => {
    const theirs = () => has('[aria-label="A worker\'s memory"]')
    await render('manual', null, null, true)
    expect([has('[data-fold="memory"]'), theirs()]).toEqual([true, true])
    const take = (id: string) =>
      act(async () => rememberMessageBar({ [id]: false }, {}))
    await take(OWN_BUTTON.memory)
    expect([has('[data-fold="memory"]'), theirs()]).toEqual([false, true])
    await take('memory')
    expect(isInBar(rememberedMessageBar(), OWN_BUTTON.memory)).toBe(true)
    expect([has('[data-fold="memory"]'), theirs()]).toEqual([true, false])
  })

  it('a right click on them leads to the choice, and it holds', async () => {
    await render()
    await act(async () =>
      toolbar()?.dispatchEvent(
        new MouseEvent('contextmenu', { bubbles: true, cancelable: true }),
      ),
    )
    const choice = [...(popup()?.querySelectorAll('label') ?? [])].find(
      (each) => each.textContent === 'Agent',
    )
    await act(async () =>
      choice?.querySelector<HTMLElement>('[role="switch"]')?.click(),
    )
    expect(rememberedMessageBar()).toEqual({ [OWN_BUTTON.agent]: false })
    expect(parts()).toEqual({ ...ALL, agent: false })
    // Taken out, Full still shows it: the list says so, or it looks broken.
    const permissions = popup()?.querySelector(
      '[role="switch"][aria-label="Permissions"]',
    )
    const note = permissions?.getAttribute('aria-describedby') ?? ''
    expect(document.getElementById(note)?.textContent).toMatch(/isn’t Manual/)
    // The model is no choice.
    expect(popup()?.textContent).not.toMatch(/^Model$/m)
  })
})
