// @vitest-environment jsdom

import { act, StrictMode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { briefCall } from '@/lib/sessions/brief-call.fixtures'
import { outputs } from '@/lib/sessions/brief-rows.fixtures'
import { registerExtRenderer } from '@/lib/ui-slots'
import type { FunctionCallMessage } from '@/types/chat'
import { MessageList } from './MessageList'

const placeholder: FunctionCallMessage = {
  id: 'e_assistant:2',
  role: 'function-call',
  functionCallId: 'call-list',
  functionId: 'engine::functions::list',
  input: undefined,
  createdAt: 0,
  durationMs: 10,
  unloaded: true,
  resultEntryId: 'e_result',
}
const hydrated: FunctionCallMessage = {
  ...placeholder,
  unloaded: false,
  input: { worker: 'code-runner' },
  output: {
    functions: [
      { function_id: 'code-runner::run', worker_name: 'code-runner' },
    ],
  },
}
const title = '[data-message-action="toggle"]'
const caret = '[data-message-action="toggle-caret"]'
const skeleton = '[data-function-call-skeleton]'
const failed = '[data-function-call-load-failed]'
const retry = '[data-message-action="retry-load"]'
const card = '[data-message-role="function-call"]'

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(() => root.unmount())
  container.remove()
  vi.unstubAllGlobals()
})

async function click(selector: string) {
  const button = container.querySelector<HTMLButtonElement>(selector)
  expect(button).not.toBeNull()
  await act(() => button?.click())
}

/** Let a loader's promise settle and the card commit its outcome. */
const settle = () =>
  act(() => new Promise<void>((resolve) => setTimeout(resolve, 0)))

async function render(
  messages: FunctionCallMessage[],
  onLoadActivityEntries?: (ids: string[]) => Promise<boolean> | undefined,
  defaultOpenCalls = false,
) {
  await act(() => {
    root.render(
      <StrictMode>
        <MessageList
          messages={messages}
          onLoadActivityEntries={onLoadActivityEntries}
          defaultOpenCalls={defaultOpenCalls}
        />
      </StrictMode>,
    )
  })
}

describe('historical call details hydration', () => {
  it.each([title, caret])('loads a single call through %s', async (toggle) => {
    const load = vi.fn()
    await render([placeholder], load)
    expect(load).not.toHaveBeenCalled()
    expect(container.querySelector(skeleton)).toBeNull()

    await click(toggle)
    expect(load).toHaveBeenCalledExactlyOnceWith(['e_assistant', 'e_result'])
    expect(container.querySelector(skeleton)).not.toBeNull()

    // The entry upsert can change the block index; call identity stays stable.
    await render([{ ...hydrated, id: 'e_assistant:3' }], load)
    expect(container.querySelector(skeleton)).toBeNull()
    expect(container.textContent).toContain('code-runner::run')
    expect(load).toHaveBeenCalledTimes(1)
  })

  it('loads default-open cards once and retries only after closing and reopening', async () => {
    const load = vi.fn()
    await render([placeholder], load, true)
    expect(load).toHaveBeenCalledExactlyOnceWith(['e_assistant', 'e_result'])

    // New parent callbacks must not cause a failed load to loop on rerenders.
    await render([{ ...placeholder }], (ids) => load(ids), true)
    expect(load).toHaveBeenCalledTimes(1)
    await click(title)
    expect(load).toHaveBeenCalledTimes(1)
    await click(caret)
    expect(load).toHaveBeenCalledTimes(2)
  })

  it('does not ask again when the block index shifts before the result lands', async () => {
    const load = vi.fn()
    await render([placeholder], load, true)
    expect(load).toHaveBeenCalledTimes(1)
    // The call entry hydrated (re-deriving the id) but its result is still
    // on the way: the open card keeps waiting instead of asking again.
    await render([{ ...placeholder, id: 'e_assistant:3' }], load, true)
    expect(load).toHaveBeenCalledTimes(1)
    expect(container.querySelector(skeleton)).not.toBeNull()
  })

  it.each([{ pendingApproval: true }, { running: true }])(
    'never hydrates a live placeholder %o',
    async (flags) => {
      const load = vi.fn()
      await render([{ ...placeholder, ...flags }], load, true)
      expect(load).not.toHaveBeenCalled()
      expect(container.querySelector(skeleton)).toBeNull()
    },
  )

  it('only loads the opened call, leaving hidden history lazy', async () => {
    const load = vi.fn()
    const hidden = {
      ...placeholder,
      id: 'e_older:0',
      functionCallId: 'older-call',
      resultEntryId: 'e_older_result',
    }
    await render([hidden, placeholder], load)
    expect(load).not.toHaveBeenCalled()
    // Collapsed: only the latest call is mounted; the older one waits.
    expect(container.querySelectorAll(card)).toHaveLength(1)
    await click(title)
    expect(load).toHaveBeenCalledExactlyOnceWith(['e_assistant', 'e_result'])
  })

  it('asks for a group that opens without the long outputs, once', async () => {
    const load = vi.fn()
    const inBrief = {
      ...placeholder,
      id: 'e_brief:0',
      functionCallId: 'brief-call',
      functionId: 'coder::search',
      resultEntryId: 'e_brief_result',
      input: { path: 'a.ts' },
      brief: { bytes: 9_000, content: [], details: { matches: [null, null] } },
    }
    await render([inBrief, placeholder], load)
    // Its words are those of the whole output, and the row is no failure.
    await click('.chat-tool-group__head')
    expect(load).toHaveBeenCalledExactlyOnceWith(['e_assistant', 'e_result'], {
      closed: true,
    })
    expect(container.textContent).toContain('2 matches')
    expect(container.querySelector(skeleton)).toBeNull()
    // Opening the row asks for its whole output.
    await click(title)
    expect(load).toHaveBeenLastCalledWith(['e_brief', 'e_brief_result'])
  })

  it.each([
    'desk::shell::exec',
    'shell::exec',
    'database::query',
    'fp::pipe',
    'fp::batch',
    'browser::elements',
    'github::pr::list',
    'memory::recall',
    'mcp-client::process::logs',
    'sandbox::run',
    'code-runner::run',
    'engine::functions::list',
    'harness::status',
    'workflow::status',
    'state::list',
    'directory::search_functions',
    'pdf::extract-text',
  ])(
    'keeps the folded group and the words of %s through opening and closing',
    async (calledAs) => {
      const load = vi.fn()
      const name = calledAs.replace(/^desk::/, '')
      const { whole, closed, opened } = briefCall(
        name,
        outputs[name][0],
        calledAs,
      )
      const earlier = {
        ...hydrated,
        id: 'e_previous:0',
        resultEntryId: 'e_previous_result',
        output: { error: 'failed' },
      }
      const words = () => ({
        title: container.querySelector('.chat-tool-row__title')?.textContent,
        subtitle: container.querySelector('.chat-tool-row__subtitle')
          ?.textContent,
        fact: container.querySelector('.chat-tool-row__meta')?.textContent,
        status: container
          .querySelector(card)
          ?.getAttribute('data-function-status'),
        group: container.querySelector('.chat-tool-group__head')?.textContent,
      })
      await render([earlier, whole], load)
      const expected = words()
      expect(expected.status).toBe('done')
      expect(expected.group).toContain('1 failed')
      expect(container.querySelectorAll(card)).toHaveLength(1)
      if (name !== calledAs) expect(expected.title).toContain(calledAs)
      await render([earlier, closed], load)
      expect(words()).toEqual(expected)
      // Names outside the exact list are fetched as soon as they appear.
      if (name === calledAs) expect(load).not.toHaveBeenCalled()
      await click(title)
      expect(load).toHaveBeenLastCalledWith(['e_assistant', 'e_result'])
      if (name === calledAs) expect(load).toHaveBeenCalledTimes(1)
      await render([earlier, opened], load)
      await click(title)
      expect(words()).toEqual(expected)
    },
  )

  it('shows a running command and its eventual failure without a detail read', async () => {
    const load = vi.fn()
    const call = {
      ...hydrated,
      functionId: 'shell::exec',
      input: { argv: ['make'] },
    }
    await render(
      [{ ...call, running: true, output: undefined, resultEntryId: undefined }],
      load,
    )
    expect(
      container.querySelector(card)?.getAttribute('data-function-status'),
    ).toBe('running')
    const output = {
      error: { message: 'make failed', details: { exit_code: 1 } },
    }
    await render([{ ...call, output }], load)
    expect(container.querySelector(title)?.textContent).toContain('make failed')
    await click(title)
    expect(load).not.toHaveBeenCalled()
  })

  it('keeps a group in brief until another renderer needs the whole result', async () => {
    const load = vi.fn()
    const functionId = 'shell::exec'
    const renderer = {
      id: 'one',
      isMatch: (id: string) => id === functionId,
      tryRender: () => null,
      rowSummary: () => ({ title: 'Build' }),
      rowFromBrief: [functionId],
    }
    const remove = registerExtRenderer({
      scope: 'one',
      path: 'one/page.js',
      renderer,
    })
    const shell = {
      ...placeholder,
      id: 'e_shell:0',
      functionId,
      functionCallId: 'shell-call',
      resultEntryId: 'e_shell_result',
      input: { argv: ['make'] },
      brief: { bytes: 9000, content: [], details: { exit_code: 0 } },
    }
    const failedCall = { ...hydrated, output: { error: 'no such function' } }
    let cleanUpSecond: (() => void) | undefined
    try {
      await render([shell, failedCall], load)
      expect(
        container.querySelector('.chat-tool-group__head')?.textContent,
      ).toContain('1 failed')
      await click('.chat-tool-group__head')
      expect(container.textContent).toContain('exit 0')
      expect(load).not.toHaveBeenCalled()
      await act(() => {
        cleanUpSecond = registerExtRenderer({
          scope: 'two',
          path: 'two/page.js',
          renderer: { ...renderer, id: 'two', rowFromBrief: [] },
        })
      })
      expect(load).toHaveBeenCalledExactlyOnceWith([
        'e_shell',
        'e_shell_result',
      ])
    } finally {
      await act(() => {
        cleanUpSecond?.()
        remove()
      })
    }
  })

  // The page was read before the renderer was here that words this function.
  it('fetches a result whose row nobody says can do with its brief', async () => {
    const load = vi.fn()
    const row = {
      ...placeholder,
      functionId: 'orders::list',
      input: {},
      brief: { bytes: 9_000, content: [], details: null },
    }
    await render([row], load)
    expect(load).toHaveBeenCalledExactlyOnceWith(['e_assistant', 'e_result'])
  })

  it('does not request a loaded call, then asks once if it is elided again', async () => {
    const load = vi.fn()
    await render([hydrated], load, true)
    expect(load).not.toHaveBeenCalled()
    // A reconnect re-read elided the open row: hydrate it again, once.
    await render([placeholder], load, true)
    expect(load).toHaveBeenCalledExactlyOnceWith(['e_assistant', 'e_result'])
  })

  it('renders the skeleton without a loader on surfaces that have none', async () => {
    await render([placeholder], undefined, true)
    expect(container.querySelector(skeleton)).not.toBeNull()
  })

  it('swaps the skeleton for a retry row when the read fails', async () => {
    const load = vi
      .fn<(ids: string[]) => Promise<boolean>>()
      .mockResolvedValueOnce(false)
      .mockResolvedValueOnce(true)
    await render([placeholder], load, true)
    await settle()
    expect(load).toHaveBeenCalledTimes(1)
    expect(container.querySelector(failed)).not.toBeNull()
    expect(container.querySelector(skeleton)).toBeNull()

    await click(retry)
    await settle()
    expect(load).toHaveBeenCalledTimes(2)
    expect(container.querySelector(failed)).toBeNull()
    expect(container.querySelector(skeleton)).not.toBeNull()
  })

  it('fetches display placeholders when their page arrives, once', async () => {
    const load = vi.fn()
    const spawn: FunctionCallMessage = {
      ...placeholder,
      id: 'e_spawn:0',
      functionCallId: 'spawn-call',
      functionId: 'harness::spawn',
      resultEntryId: 'e_spawn_result',
    }
    await render([spawn, placeholder], load)
    expect(load).toHaveBeenCalledExactlyOnceWith(['e_spawn', 'e_spawn_result'])
    await render([spawn, { ...placeholder }], load)
    expect(load).toHaveBeenCalledTimes(1)
  })

  it('drops a failure that lands after the card closed', async () => {
    let fail: (ok: boolean) => void = () => {}
    const load = vi.fn(
      () => new Promise<boolean>((resolve) => (fail = resolve)),
    )
    await render([placeholder], load, true)
    await click(title)
    fail(false)
    await settle()
    await click(title)
    await settle()
    expect(load).toHaveBeenCalledTimes(2)
    expect(container.querySelector(failed)).toBeNull()
    expect(container.querySelector(skeleton)).not.toBeNull()
  })
})

describe('filesystem-access prompt for a call in another namespace', () => {
  it('names the namespace and passes it and the hold on allow', async () => {
    const resolve = vi.fn(async () => {})
    const held: FunctionCallMessage = {
      id: 'e_fs:0',
      role: 'function-call',
      functionId: 'shell::fs::read',
      input: { path: '/data/report.txt' },
      createdAt: 0,
      pendingApproval: true,
      sessionId: 'session-1',
      functionCallId: 'function-call-1',
      namespace: 'laptop',
      filesystemAccess: { requestedRoot: '/data' },
      pendingAt: 7,
    }
    await act(() => {
      root.render(
        <MessageList messages={[held]} onResolveFilesystemAccess={resolve} />,
      )
    })

    expect(container.textContent).toContain(
      'the approved function reached this folder in namespace laptop and paused before accessing it.',
    )
    const once = [...container.querySelectorAll('button')].find(
      (b) => b.textContent === 'allow once',
    )
    await act(() => once?.click())
    expect(resolve).toHaveBeenCalledExactlyOnceWith(
      'session-1',
      'function-call-1',
      'once',
      'laptop',
      7,
    )
  })
})

describe('approval buttons for a call in another namespace', () => {
  it('forward the call namespace and the hold on approve, deny and approve always', async () => {
    const resolve = vi.fn(async () => {})
    const always = vi.fn(async () => {})
    const held: FunctionCallMessage = {
      id: 'e_ap:0',
      role: 'function-call',
      functionId: 'state::list',
      input: {},
      createdAt: 0,
      pendingApproval: true,
      sessionId: 'session-1',
      functionCallId: 'function-call-1',
      namespace: 'laptop',
      pendingAt: 7,
    }
    const show = () =>
      act(() => {
        root.render(
          <MessageList
            key={Math.random()}
            messages={[held]}
            onResolveApproval={resolve}
            onAlwaysAllow={always}
          />,
        )
      })
    // A click leaves the card submitting, so each action gets a fresh mount.
    await show()
    await click('[data-message-action="approve"]')
    expect(resolve).toHaveBeenLastCalledWith(
      'session-1',
      'function-call-1',
      'allow',
      'laptop',
      7,
    )
    await show()
    await click('[data-message-action="deny"]')
    expect(resolve).toHaveBeenLastCalledWith(
      'session-1',
      'function-call-1',
      'deny',
      'laptop',
      7,
    )
    await show()
    await click('[data-message-action="always-allow"]')
    expect(always).toHaveBeenCalledExactlyOnceWith(
      'session-1',
      'function-call-1',
      'state::list',
      'laptop',
      7,
    )
  })
})
