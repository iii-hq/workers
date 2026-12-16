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
    await startAcpSignIn('codex')
    await chooseAcpSignIn('s1', 'device')
    await acpSignInStatus('s1', 3)
    await cancelAcpSignIn('s1')
    const short = { timeoutMs: 35_000 }
    expect(call.mock.calls).toEqual([
      ['acp-client::sign_in::start', { agent: 'codex' }, short],
      ['acp-client::sign_in::choose', { id: 's1', method: 'device' }, short],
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
    expect(await startAcpSignIn('codex')).toEqual({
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
    })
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
    { ...wire, state: 'terminal' },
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
        canSignIn: true,
        canSignOut: false,
      },
      {
        agent: 'old',
        harness: 'acp-old',
        name: 'Old',
        state: 'ready',
        canSignIn: false,
        canSignOut: false,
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
    })
    expect(await signOutAcpAgent('codex')).toEqual({
      agent: 'codex',
      harness: 'acp-codex',
      name: 'Codex',
      state: 'sign_in',
      canSignIn: true,
      canSignOut: false,
    })
    expect(call).toHaveBeenCalledWith('acp-client::sign_out', {
      agent: 'codex',
    })
  })
})
