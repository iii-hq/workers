// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { ChatBackend } from '@/lib/backend'
import { confirmMove } from '@/lib/backend/approval-settings'
import type { HarnessSwitchResult } from '@/lib/backend/types'
import { parseHarnessCatalog } from '@/lib/harnesses'
import { getSession } from '@/lib/sessions/api'
import { useHarnessSwitch } from './use-harness-switch'

vi.mock('@/lib/backend/approval-settings', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  confirmMove: vi.fn().mockResolvedValue('accepted'),
}))

vi.mock('@/lib/sessions/api', () => ({ getSession: vi.fn() }))

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true
const cleanup: Array<() => void> = []
afterEach(() => {
  for (const stop of cleanup.splice(0)) stop()
  vi.clearAllMocks()
})
const button = (text: string) => {
  const found = [...document.querySelectorAll('button')].find(
    (b) => b.textContent === text,
  )
  if (!found) throw new Error(`Missing button: ${text}`)
  return found
}

const catalog = parseHarnessCatalog({
  harnesses: [
    {
      id: 'codex',
      name: 'Codex',
      state: 'ready',
      capabilities: { switch_from: true, switch_to: true },
    },
    {
      id: 'claude-code',
      name: 'Claude Code',
      state: 'ready',
      capabilities: { switch_from: true, switch_to: true },
    },
  ],
})
const claude = catalog.harnesses[1]
const CONFIRM_TEXT =
  'It gets the earlier messages as text. The current agent’s process ends and its memory does not carry over. A command it left running in the background may keep running; this chat stops following it.'

function setup(result?: HarnessSwitchResult, harness = 'codex') {
  const switchHarness = vi.fn().mockResolvedValue(result)
  const backend = { id: 'real', switchHarness } as unknown as ChatBackend
  const onSwitched = vi.fn()
  const onStayed = vi.fn()
  const onNotice = vi.fn()
  const onNewChat = vi.fn()
  let latest!: ReturnType<typeof useHarnessSwitch>
  const root = createRoot(
    document.body.appendChild(document.createElement('div')),
  )
  function Probe() {
    latest = useHarnessSwitch({
      backend,
      sessionId: 's-1',
      harness,
      catalog,
      onSwitched,
      onStayed,
      onNotice,
      onNewChat,
    })
    return <>{latest.dialog}</>
  }
  act(() => root.render(<Probe />))
  cleanup.push(() => act(() => root.unmount()))
  return {
    api: () => latest,
    switchHarness,
    onSwitched,
    onStayed,
    onNotice,
    onNewChat,
  }
}

it('asks once, then switches and hands the new harness over', async () => {
  const { api, switchHarness, onSwitched, onStayed, onNotice } = setup({
    status: 'switched',
    from: 'codex',
    to: 'claude-code',
  })
  const pick = { model: 'claude-code::opus', effort: 'high' }
  let done!: Promise<void>
  await act(async () => {
    done = api().request(claude, pick)
  })
  expect(document.body.textContent).toContain('Continue in Claude Code?')
  expect(document.body.textContent).toContain(CONFIRM_TEXT)
  await act(async () => {
    button('Continue').click()
    await done
  })
  expect(switchHarness).toHaveBeenCalledTimes(1)
  expect(switchHarness).toHaveBeenCalledWith('s-1', 'claude-code')
  // What was picked goes along, for the chat to start on there.
  expect(onSwitched).toHaveBeenCalledWith('claude-code', pick)
  expect(onStayed).not.toHaveBeenCalled()
  expect(onNotice).not.toHaveBeenCalled()
})

it('does nothing when the person cancels', async () => {
  const { api, switchHarness, onSwitched } = setup({
    status: 'switched',
    from: 'codex',
    to: 'claude-code',
  })
  let done!: Promise<void>
  await act(async () => {
    done = api().request(claude)
  })
  await act(async () => {
    button('Cancel').click()
    await done
  })
  expect(switchHarness).not.toHaveBeenCalled()
  expect(onSwitched).not.toHaveBeenCalled()
})

it('shows a refusal’s sentence as a notice, word for word', async () => {
  const sentence =
    'This chat has observers that would notify it: deploy finished. Remove them, then switch.'
  const { api, onSwitched, onStayed, onNotice } = setup({
    status: 'refused',
    code: 'switch_refused',
    message: sentence,
  })
  let done!: Promise<void>
  await act(async () => {
    done = api().request(claude)
  })
  await act(async () => {
    button('Continue').click()
    await done
  })
  expect(onStayed).toHaveBeenCalledOnce()
  expect(onNotice).toHaveBeenCalledWith(sentence)
  expect(onSwitched).not.toHaveBeenCalled()
})

it('follows a chat another client moved, and says the message was not sent', async () => {
  vi.mocked(getSession).mockResolvedValue({ harness: 'claude-code' } as never)
  const { api, onSwitched, onNotice } = setup()
  await act(async () => {
    await api().followMove('harness::send failed — harness_mismatch: …')
  })
  expect(getSession).toHaveBeenCalledWith('s-1')
  expect(onSwitched).toHaveBeenCalledWith('claude-code')
  expect(onNotice).toHaveBeenCalledWith(
    'This chat now runs in Claude Code. Your message was not sent: send it again.',
  )
})

it('follows the stored agent on sessions without a harness field', async () => {
  vi.mocked(getSession).mockResolvedValue({
    metadata: { agent: 'claude-code' },
  } as never)
  const { api, onSwitched } = setup()
  await act(async () => api().followMove('harness_mismatch'))
  expect(onSwitched).toHaveBeenCalledWith('claude-code')
})

it('falls back to the send’s own error when the session cannot be read', async () => {
  vi.mocked(getSession).mockRejectedValue(new Error('down'))
  const { api, onSwitched, onNotice } = setup()
  await act(async () => {
    await api().followMove('harness::send failed — harness_mismatch: x')
  })
  expect(onSwitched).not.toHaveBeenCalled()
  expect(onNotice).toHaveBeenCalledWith(
    'harness::send failed — harness_mismatch: x',
  )
})

it('a second request while one is in flight does nothing', async () => {
  const { api, switchHarness, onSwitched } = setup()
  let settle!: (result: HarnessSwitchResult) => void
  switchHarness.mockReturnValueOnce(
    new Promise<HarnessSwitchResult>((resolve) => {
      settle = resolve
    }),
  )
  let done!: Promise<void>
  await act(async () => {
    done = api().request(claude)
  })
  await act(async () => {
    button('Continue').click()
  })
  // Not awaited: without the guard it would wait on a second confirm.
  await act(async () => {
    void api().request(catalog.harnesses[0])
  })
  expect(switchHarness).toHaveBeenCalledTimes(1)
  expect(switchHarness).toHaveBeenCalledWith('s-1', 'claude-code')
  expect(document.body.textContent).not.toContain('Continue in Codex?')
  await act(async () => {
    settle({ status: 'switched', from: 'codex', to: 'claude-code' })
    await done
  })
  expect(onSwitched).toHaveBeenCalledTimes(1)
})

it('pending is true only while the switch call runs', async () => {
  const sentence = 'A turn is running. Wait for it to end, then switch.'
  const { api, switchHarness, onNotice } = setup()
  let settle!: (result: HarnessSwitchResult) => void
  switchHarness.mockReturnValueOnce(
    new Promise<HarnessSwitchResult>((resolve) => {
      settle = resolve
    }),
  )
  let done!: Promise<void>
  await act(async () => {
    done = api().request(claude)
  })
  expect(document.body.textContent).toContain('Continue in Claude Code?')
  expect(api().pending).toBe(false)
  await act(async () => {
    button('Continue').click()
  })
  expect(switchHarness).toHaveBeenCalledTimes(1)
  expect(api().pending).toBe(true)
  await act(async () => {
    settle({ status: 'refused', code: 'switch_refused', message: sentence })
    await done
  })
  expect(api().pending).toBe(false)
  expect(onNotice).toHaveBeenCalledWith(sentence)
})

it('offers a new chat there when this one can never go', async () => {
  const { api, switchHarness, onNotice, onNewChat } = setup({
    status: 'refused',
    code: 'switch_refused',
    reason: 'not_switchable',
    message: 'This chat is read-only, so its harness can’t change.',
  })
  const pick = { model: 'claude-code::opus', effort: 'high' as const }
  const ask = async (answer: string) => {
    let done!: Promise<void>
    await act(async () => {
      done = api().request(claude, pick)
    })
    await act(async () => button('Continue').click())
    expect(document.body.textContent).toContain('This chat is read-only')
    expect(document.body.textContent).not.toContain('anyway')
    await act(async () => {
      button(answer).click()
      await done
    })
  }
  await ask('Cancel')
  expect(onNewChat).not.toHaveBeenCalled()
  await ask('New chat in Claude Code')
  expect(onNewChat).toHaveBeenCalledWith('claude-code', pick)
  expect(switchHarness).toHaveBeenCalledTimes(2)
  expect(onNotice).not.toHaveBeenCalled()
})

describe('when the old agent’s worker is gone', () => {
  const sentence =
    'Codex can’t let go of this chat: its worker is not running. What Codex remembers of it is then lost.'
  const gone: HarnessSwitchResult = {
    status: 'refused',
    code: 'switch_refused',
    message: sentence,
    workerGone: true,
  }
  async function refused(result: HarnessSwitchResult) {
    const setupResult = setup(result)
    let done!: Promise<void>
    await act(async () => {
      done = setupResult.api().request(claude)
    })
    await act(async () => {
      button('Continue').click()
    })
    return { ...setupResult, done }
  }

  it('hands the chat over anyway only after a second yes', async () => {
    const { switchHarness, onSwitched, onNotice, done } = await refused(gone)
    expect(document.body.textContent).toContain(sentence)
    expect(switchHarness).toHaveBeenCalledTimes(1)
    switchHarness.mockResolvedValue({
      status: 'switched',
      from: 'codex',
      to: 'claude-code',
    })
    await act(async () => {
      button('Hand over anyway').click()
      await done
    })
    expect(switchHarness).toHaveBeenLastCalledWith('s-1', 'claude-code', {
      anyway: true,
    })
    expect(onSwitched).toHaveBeenCalledWith('claude-code', undefined)
    expect(onNotice).not.toHaveBeenCalled()
  })

  it('leaves the chat where it is on a no', async () => {
    const { api, switchHarness, onSwitched, done } = await refused(gone)
    await act(async () => {
      button('Cancel').click()
      await done
    })
    expect(switchHarness).toHaveBeenCalledTimes(1)
    expect(onSwitched).not.toHaveBeenCalled()
    expect(api().pending).toBe(false)
  })

  it('offers nothing when the worker is there and did not let go', async () => {
    const { onNotice, done } = await refused({ ...gone, workerGone: undefined })
    await act(async () => done)
    expect(document.body.textContent).not.toContain('Hand over anyway')
    expect(onNotice).toHaveBeenCalledWith(sentence)
  })
})

it('asks for the yes a move needs, again when the question is another one', async () => {
  const asks = (id: string, message: string): HarnessSwitchResult => ({
    status: 'refused',
    code: 'switch_refused',
    reason: 'needs_yes',
    message,
    question: { id, sentence: message, mode: 'auto', valid_for_ms: 60000 },
  })
  const { api, switchHarness, onSwitched, onNotice } = setup()
  switchHarness
    .mockResolvedValueOnce(asks('yes_1', 'It may ask less.'))
    .mockResolvedValueOnce(asks('yes_2', 'It asks nothing.'))
    .mockResolvedValueOnce({
      status: 'switched',
      from: 'codex',
      to: 'claude-code',
    })
  let done!: Promise<void>
  await act(async () => {
    done = api().request(claude)
  })
  await act(async () => button('Continue').click())
  expect(document.body.textContent).toContain('It may ask less.')
  // The second half of a double click on "Continue".
  await act(async () =>
    button('Agree and hand over').dispatchEvent(
      new MouseEvent('click', { bubbles: true, detail: 2 }),
    ),
  )
  expect(switchHarness).toHaveBeenCalledTimes(1)
  vi.mocked(confirmMove).mockResolvedValueOnce('changed')
  await act(async () => button('Agree and hand over').click())
  expect(document.body.textContent).toContain('It asks nothing.')
  expect(onSwitched).not.toHaveBeenCalled()
  await act(async () => {
    const all = [...document.querySelectorAll('button')].filter(
      ({ textContent }) => textContent === 'Agree and hand over',
    )
    all[all.length - 1].click()
    await done
  })
  expect(confirmMove).toHaveBeenCalledTimes(2)
  expect(confirmMove).toHaveBeenNthCalledWith(1, 's-1', 'claude-code', {
    id: 'yes_1',
    mode: 'auto',
    valid_for_ms: 60000,
    sentence: 'It may ask less.',
  })
  expect(confirmMove).toHaveBeenNthCalledWith(2, 's-1', 'claude-code', {
    id: 'yes_2',
    mode: 'auto',
    valid_for_ms: 60000,
    sentence: 'It asks nothing.',
  })
  expect(switchHarness.mock.calls).toEqual(
    Array(3).fill(['s-1', 'claude-code']),
  )
  expect(onSwitched).toHaveBeenCalledOnce()
  expect(onNotice).not.toHaveBeenCalled()
})

it('shows an incomplete question without offering to agree', async () => {
  const { api, switchHarness, onNotice } = setup({
    status: 'refused',
    code: 'switch_refused',
    reason: 'needs_yes',
    message: 'A question.',
    question: { id: 'yes_1', sentence: 'It may ask less.' },
  })
  let done!: Promise<void>
  await act(async () => {
    done = api().request(claude)
  })
  await act(async () => {
    button('Continue').click()
    await done
  })
  expect(onNotice).toHaveBeenCalledExactlyOnceWith('It may ask less.')
  expect(confirmMove).not.toHaveBeenCalled()
  expect(switchHarness).toHaveBeenCalledOnce()
})

it('leaves an immediate move alone if the gate cannot accept the decision', async () => {
  const { api, switchHarness, onSwitched, onNotice } = setup({
    status: 'refused',
    code: 'switch_refused',
    reason: 'needs_yes',
    message: 'It may ask less.',
    question: {
      id: 'yes_1',
      sentence: 'It may ask less.',
      mode: 'manual',
      valid_for_ms: 60000,
    },
  })
  vi.mocked(confirmMove).mockResolvedValueOnce('refused')
  let done!: Promise<void>
  await act(async () => {
    done = api().request(claude)
  })
  await act(async () => button('Continue').click())
  await act(async () => {
    button('Agree and hand over').click()
    await done
  })
  expect(switchHarness).toHaveBeenCalledOnce()
  expect(onSwitched).not.toHaveBeenCalled()
  expect(onNotice).toHaveBeenCalledExactlyOnceWith(
    "This can't be confirmed here yet. Stay with Codex, or start a new chat with Claude Code.",
  )
  expect(api().pending).toBe(false)
})

it('says what stays with iii when the chat is iii’s own', async () => {
  const { api } = setup(undefined, 'iii')
  await act(async () => {
    void api().request(claude)
  })
  expect(document.body.textContent).toContain(
    'A profile, instructions, skills or hooks chosen for this chat stay with iii',
  )
  expect(document.body.textContent).not.toContain(CONFIRM_TEXT)
})

it('reads who has the chat after a failure that is no refusal', async () => {
  vi.mocked(getSession).mockResolvedValue({ harness: 'claude-code' } as never)
  const { api, onSwitched, onNotice } = setup({
    status: 'refused',
    code: 'harness/state',
    message: 'The state could not be saved.',
  })
  let done!: Promise<void>
  await act(async () => {
    done = api().request(claude)
  })
  await act(async () => {
    button('Continue').click()
    await done
  })
  expect(onNotice).toHaveBeenCalledWith('The state could not be saved.')
  expect(onSwitched).toHaveBeenCalledWith('claude-code')
})
