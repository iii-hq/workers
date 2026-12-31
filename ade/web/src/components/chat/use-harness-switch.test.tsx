// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import type { ChatBackend } from '@/lib/backend'
import type { HarnessSwitchResult } from '@/lib/backend/types'
import { parseHarnessCatalog } from '@/lib/harnesses'
import { getSession } from '@/lib/sessions/api'
import { useHarnessSwitch } from './use-harness-switch'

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

function setup(result?: HarnessSwitchResult) {
  const switchHarness = vi.fn().mockResolvedValue(result)
  const backend = { id: 'real', switchHarness } as unknown as ChatBackend
  const onSwitched = vi.fn()
  const onStayed = vi.fn()
  const onNotice = vi.fn()
  let latest!: ReturnType<typeof useHarnessSwitch>
  const root = createRoot(
    document.body.appendChild(document.createElement('div')),
  )
  function Probe() {
    latest = useHarnessSwitch({
      backend,
      sessionId: 's-1',
      catalog,
      onSwitched,
      onStayed,
      onNotice,
    })
    return <>{latest.dialog}</>
  }
  act(() => root.render(<Probe />))
  cleanup.push(() => act(() => root.unmount()))
  return { api: () => latest, switchHarness, onSwitched, onStayed, onNotice }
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
