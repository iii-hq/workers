// @vitest-environment jsdom

import { act, StrictMode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { FunctionCallMessage, Message } from '@/types/chat'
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

describe('how long the last turn worked', () => {
  it('stays while a /compact sent after it runs', () => {
    const host = document.createElement('div')
    const root = createRoot(host)
    const turn: Message[] = [
      { id: 'e_idem_a', role: 'user', content: 'go', createdAt: 1_000 },
      {
        id: 'e_t_1_0_assistant:1',
        role: 'function-call',
        functionId: 'shell::run',
        input: {},
        output: { ok: true },
        createdAt: 2_000,
      },
      {
        id: 'e_t_1_1_assistant:0',
        role: 'assistant',
        content: 'Done.',
        createdAt: 49_000,
      },
    ]
    const show = (messages: Message[], phase: 'idle' | 'waiting') =>
      act(() =>
        root.render(
          <MessageList messages={messages} turnVisualPhase={phase} />,
        ),
      )
    const worked = () => host.querySelector('[data-turn-worked]')?.textContent
    show(turn, 'waiting')
    expect(worked()).toBeUndefined()
    show(turn, 'idle')
    expect(worked()).toBe('Worked for 48s')
    show(
      [
        ...turn,
        {
          id: 'e_cmd_1',
          role: 'user',
          content: '/compact',
          command: true,
          createdAt: 50_000,
        },
      ],
      'waiting',
    )
    expect(worked()).toBe('Worked for 48s')
    act(() => root.unmount())
  })

  it('waits for the end of a turn whose Stop has not landed', () => {
    const host = document.createElement('div')
    const root = createRoot(host)
    const turn: Message[] = [
      { id: 'e_idem_a', role: 'user', content: 'go', createdAt: 1_000 },
      {
        id: 'e_t_1_0_assistant:1',
        role: 'function-call',
        functionId: 'shell::run',
        input: {},
        output: { ok: true },
        createdAt: 2_000,
      },
      {
        id: 'e_t_1_1_assistant:0',
        role: 'assistant',
        content: 'So far',
        createdAt: 9_000,
      },
    ]
    const show = (phase: 'idle' | 'answering', stopping: boolean) =>
      act(() =>
        root.render(
          <MessageList
            messages={turn}
            turnVisualPhase={phase}
            stopping={stopping}
          />,
        ),
      )
    const worked = () => host.querySelector('[data-turn-worked]')?.textContent
    show('answering', false)
    show('idle', true)
    expect(worked()).toBeUndefined()
    // The Stop failed: the agent goes on, and so does the turn.
    show('answering', false)
    expect(worked()).toBeUndefined()
    show('idle', false)
    expect(worked()).toBe('Worked for 8s')
    act(() => root.unmount())
  })
})

describe('who wrote the first reply', () => {
  const ask = (n: number): Message => ({
    id: `e_idem_${n}`,
    role: 'user',
    content: 'go',
    createdAt: n,
  })
  const reply = (n: number, model: string, agent?: string): Message => ({
    id: `e_t_${n}_0_assistant:0`,
    role: 'assistant',
    content: 'Done.',
    createdAt: n,
    model,
    agent,
  })
  const iii = (model: string | null) => ({ agent: 'iii', model })
  const mount = () => {
    const host = document.createElement('div')
    const root = createRoot(host)
    return {
      show: (
        messages: Message[],
        composer?: { agent: string; model: string | null },
        sessionId = 's1',
      ) => {
        act(() =>
          root.render(
            <MessageList
              messages={messages}
              composer={composer}
              sessionId={sessionId}
            />,
          ),
        )
        // The agent and the model each reply is headed by, null for none.
        return [
          ...host.querySelectorAll('[data-message-role="assistant"]'),
        ].map((article) => {
          const names = article.querySelectorAll(
            '.chat-agent-name, .chat-agent-model .truncate',
          )
          return names.length > 0
            ? [...names].map((name) => name.textContent).join(' · ')
            : null
        })
      },
      done: () => act(() => root.unmount()),
    }
  }
  const chat = [ask(1), reply(1, 'gpt-6-astra')]

  it('is not said where the composer names the same agent and model', () => {
    const { show, done } = mount()
    expect(show(chat, iii('openai::gpt-6-astra'))).toEqual([null])
    // Nor for the same model by a longer id, nor before a model is known.
    expect(
      show(
        [ask(2), reply(2, 'claude-haiku-4-5-20251001')],
        iii('x::claude-haiku-4-5'),
        's2',
      ),
    ).toEqual([null])
    expect(
      show(
        [ask(3), reply(3, 'claude-opus-5-6[1m]')],
        iii('x::claude-opus-5-6'),
        's3',
      ),
    ).toEqual([null])
    expect(show(chat, iii(null), 's4')).toEqual([null])
    done()
  })

  it('is said in a chat without a composer', () => {
    const { show, done } = mount()
    expect(show(chat)).toEqual(['Agent · GPT-6 Astra'])
    done()
  })

  it('is said once the chat goes on with another model, not while one is picked', () => {
    const { show, done } = mount()
    expect(show(chat, iii('openai::gpt-6-astra'))).toEqual([null])
    expect(show(chat, iii('openai::gpt-6-luna'))).toEqual([null])
    expect(show([...chat, ask(2)], iii('openai::gpt-6-luna'))).toEqual([
      'Agent · GPT-6 Astra',
    ])
    expect(
      show(
        [...chat, ask(2), reply(2, 'gpt-6-luna')],
        iii('openai::gpt-6-luna'),
      ),
    ).toEqual(['Agent · GPT-6 Astra', 'Agent · GPT-6 Luna'])
    done()
  })

  it('is said when a chat opens on another model than its first reply', () => {
    const { show, done } = mount()
    expect(show(chat, iii('openai::gpt-6-luna'))).toEqual([
      'Agent · GPT-6 Astra',
    ])
    done()
  })

  it('counts no pick when older messages load, and follows a reply on another model', () => {
    const { show, done } = mount()
    const page = [reply(1, 'gpt-6-astra'), reply(2, 'gpt-6-astra')]
    expect(show(page, iii('openai::gpt-6-astra'))).toEqual([null, null])
    expect(show([ask(1), ...page], iii('openai::gpt-6-luna'))).toEqual([
      null,
      null,
    ])
    // Another client's send: the chat's model is read off its latest reply.
    const others = [...chat, ask(2)]
    expect(show(others, iii('openai::gpt-6-astra'), 's2')).toEqual([null])
    expect(
      show(
        [...others, reply(2, 'gpt-6-luna')],
        iii('openai::gpt-6-luna'),
        's2',
      )[0],
    ).toBe('Agent · GPT-6 Astra')
    done()
  })

  it('is not said in a chat continued from the same agent', () => {
    const { show, done } = mount()
    expect(
      show([ask(1), reply(1, 'gpt-6-astra', 'codex')], {
        agent: 'acp-codex',
        model: 'acp-codex::gpt-6-astra',
      }),
    ).toEqual([null])
    done()
  })

  it('is said when the chat runs on another agent', () => {
    const { show, done } = mount()
    const codex = [ask(1), reply(1, 'gpt-6-astra', 'acp-codex')]
    const on = (agent: string) => ({ agent, model: 'x::gpt-6-astra' })
    expect(show(codex, on('acp-codex'))).toEqual([null])
    expect(show(codex, on('claude-code'))).toEqual(['Codex · GPT-6 Astra'])
    done()
  })
})
