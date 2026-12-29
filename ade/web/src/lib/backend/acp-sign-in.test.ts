import { afterEach, describe, expect, it, vi } from 'vitest'

const call = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call }),
}))

import {
  ACP_STATUS_TIMEOUT_MS,
  acpSignInIsOver,
  acpSignInStatus,
  cancelAcpSignIn,
  chooseAcpSignIn,
  listAcpAgents,
  probeAcpAgent,
  sendAcpSignInInput,
  signOutAcpAgent,
  startAcpSignIn,
} from './acp-sign-in'

const wire = {
  id: 's1',
  agent: 'codex',
  state: 'waiting',
  version: 3,
  no_display: true,
  other_ways: true,
  secret: {
    url: 'https://example.com/device',
    message: 'Sign in and enter this code: ABCD-EFGH',
    code: 'ABCD-EFGH',
  },
}

afterEach(() => call.mockReset())

describe('the sign-in functions', () => {
  // A lost answer must not hold the window for the default 5 minutes.
  it('call each function with its payload, and the sign-in ones with a short timeout', async () => {
    call.mockResolvedValue(wire)
    await startAcpSignIn('codex', 'w1')
    await chooseAcpSignIn('s1', 'device', 'w2')
    await acpSignInStatus('s1', 3)
    await cancelAcpSignIn('s1')
    const short = { timeoutMs: 35_000 }
    expect(call.mock.calls).toEqual([
      ['acp-client::sign_in::start', { agent: 'codex', owner: 'w1' }, short],
      [
        'acp-client::sign_in::choose',
        { id: 's1', method: 'device', owner: 'w2' },
        short,
      ],
      ['acp-client::sign_in::status', { id: 's1', version: 3 }, short],
      ['acp-client::sign_in::cancel', { id: 's1' }, short],
    ])
    expect(ACP_STATUS_TIMEOUT_MS).toBe(35_000)
  })

  it('read the state, with what the agent wrote under secret', async () => {
    call.mockResolvedValue(wire)
    const state = await acpSignInStatus('s1', 2)
    expect({ ...state, url: state.url?.href }).toEqual({
      id: 's1',
      agent: 'codex',
      state: 'waiting',
      version: 3,
      methods: [],
      noDisplay: true,
      otherWays: true,
      url: 'https://example.com/device',
      message: 'Sign in and enter this code: ABCD-EFGH',
      code: 'ABCD-EFGH',
      cols: null,
      rows: null,
      owner: null,
      output: null,
    })
  })

  it('read the methods of a choice, and no secret as nulls', async () => {
    call.mockResolvedValue({
      id: 's1',
      agent: 'codex',
      state: 'choose',
      version: 2,
      methods: [
        { id: 'device', name: 'Device code', description: 'A code' },
        { name: 'No id' },
      ],
    })
    expect(await startAcpSignIn('codex', 'w1')).toEqual({
      id: 's1',
      agent: 'codex',
      state: 'choose',
      version: 2,
      methods: [{ id: 'device', name: 'Device code', description: 'A code' }],
      noDisplay: false,
      otherWays: false,
      url: null,
      message: null,
      code: null,
      cols: null,
      rows: null,
      owner: null,
      output: null,
    })
  })

  it('read a terminal: its size, and the bytes of its output where they start', async () => {
    call.mockResolvedValue({
      id: 's1',
      agent: 'opencode',
      state: 'terminal',
      version: 4,
      other_ways: true,
      cols: 100,
      rows: 30,
      owner: 'w1',
      secret: { output: btoa('h\xe9\x1b[0m'), output_start: 7 },
    })
    const state = await acpSignInStatus('s1', 3)
    expect(state).toMatchObject({
      state: 'terminal',
      cols: 100,
      rows: 30,
      owner: 'w1',
    })
    expect(state.output?.start).toBe(7)
    expect([...(state.output?.bytes ?? [])]).toEqual([
      0x68, 0xe9, 0x1b, 0x5b, 0x30, 0x6d,
    ])
  })

  it('read output without its start as none', async () => {
    call.mockResolvedValue({ ...wire, secret: { output: btoa('x') } })
    expect((await acpSignInStatus('s1', 3)).output).toBeNull()
  })

  it('ask for output after a position only when given one', async () => {
    call.mockResolvedValue(wire)
    await acpSignInStatus('s1', 3, 7)
    await acpSignInStatus('s1', 3, null)
    await acpSignInStatus('s1', 3, 0)
    expect(call.mock.calls.map((c) => c[1])).toEqual([
      { id: 's1', version: 3, output_offset: 7 },
      { id: 's1', version: 3 },
      { id: 's1', version: 3, output_offset: 0 },
    ])
  })

  // The worker answers at once; a lost answer must not hold the next keys.
  it('send what is typed only under secret_data, with a timeout of 5 s', async () => {
    call.mockResolvedValue({})
    await sendAcpSignInInput('s1', { data: 'a\r' })
    await sendAcpSignInInput('s1', { cols: 100, rows: 30 })
    await sendAcpSignInInput('s1', { data: 'b', cols: 90, rows: 20 })
    await sendAcpSignInInput('s1', { owner: 'w1' })
    const short = { timeoutMs: 5_000 }
    expect(call.mock.calls).toEqual([
      ['acp-client::sign_in::input', { id: 's1', secret_data: 'a\r' }, short],
      ['acp-client::sign_in::input', { id: 's1', cols: 100, rows: 30 }, short],
      [
        'acp-client::sign_in::input',
        { id: 's1', secret_data: 'b', cols: 90, rows: 20 },
        short,
      ],
      ['acp-client::sign_in::input', { id: 's1', owner: 'w1' }, short],
    ])
  })

  it.each(['javascript:alert(1)', 'file:///etc/passwd', 'not a link'])(
    'read the link %s as none',
    async (url) => {
      call.mockResolvedValue({ ...wire, secret: { url } })
      expect((await acpSignInStatus('s1', 1)).url).toBeNull()
    },
  )

  it('read a link on a browser without URL.canParse', async () => {
    // Safari before 17 lacks it; the ADE supports Safari from 16.4.
    const canParse = URL.canParse
    Reflect.deleteProperty(URL, 'canParse')
    try {
      call.mockResolvedValue(wire)
      expect((await acpSignInStatus('s1', 1)).url?.href).toBe(
        'https://example.com/device',
      )
    } finally {
      URL.canParse = canParse
    }
  })

  it.each([
    { ...wire, id: undefined },
    { ...wire, id: '' },
    { ...wire, state: 'typing' },
    { ...wire, version: '3' },
    null,
  ])('reject a state the ADE cannot read', async (answer) => {
    call.mockResolvedValue(answer)
    await expect(acpSignInStatus('s1', 1)).rejects.toThrow(
      'The agent answered with a sign-in the ADE cannot read.',
    )
  })

  it('tell an over sign-in from other failures', () => {
    expect(
      acpSignInIsOver(new Error('This sign-in is over. Start a new one.')),
    ).toBe(true)
    expect(
      acpSignInIsOver({
        code: 'invocation_failed',
        message: 'This sign-in is over. Start a new one.',
      }),
    ).toBe(true)
    expect(acpSignInIsOver(new Error('timeout'))).toBe(false)
  })
})

describe('the agent rows', () => {
  it('list the agents, with the two flags false when the worker leaves them out', async () => {
    call.mockResolvedValue({
      agents: [
        {
          agent: 'codex',
          harness: 'acp-codex',
          name: 'Codex',
          state: 'sign_in',
          detail: 'Sign in first.',
          can_sign_in: true,
          can_sign_out: false,
          command: 'codex-acp',
        },
        { agent: 'old', harness: 'acp-old', name: 'Old', state: 'ready' },
      ],
      issues: [],
    })
    expect(await listAcpAgents()).toEqual([
      {
        agent: 'codex',
        harness: 'acp-codex',
        name: 'Codex',
        state: 'sign_in',
        detail: 'Sign in first.',
        canSignIn: true,
        canSignOut: false,
        keptKey: false,
        why: null,
        note: null,
      },
      {
        agent: 'old',
        harness: 'acp-old',
        name: 'Old',
        state: 'ready',
        detail: null,
        canSignIn: false,
        canSignOut: false,
        keptKey: false,
        why: null,
        note: null,
      },
    ])
    expect(call).toHaveBeenCalledWith('acp-client::agents::list', {})
  })

  it('sign out and read the row it answers', async () => {
    call.mockResolvedValue({
      agent: 'codex',
      harness: 'acp-codex',
      name: 'Codex',
      state: 'sign_in',
      can_sign_in: true,
      kept_key: true,
      why: 'Invalid API key.',
      note: 'The key stays valid.',
    })
    expect(await signOutAcpAgent('codex')).toEqual({
      agent: 'codex',
      harness: 'acp-codex',
      name: 'Codex',
      state: 'sign_in',
      detail: null,
      canSignIn: true,
      canSignOut: false,
      keptKey: true,
      why: 'Invalid API key.',
      note: 'The key stays valid.',
    })
    expect(call).toHaveBeenCalledWith('acp-client::sign_out', {
      agent: 'codex',
    })
  })

  it('probe an agent, with time for a probe that runs and its own', async () => {
    call.mockResolvedValue({ agent: 'codex', state: 'ready' })
    expect((await probeAcpAgent('codex')).state).toBe('ready')
    expect(call).toHaveBeenCalledWith(
      'acp-client::agents::probe',
      { agent: 'codex' },
      { timeoutMs: 150_000 },
    )
  })
})
