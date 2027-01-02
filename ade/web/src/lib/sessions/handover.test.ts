import { beforeEach, describe, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import {
  handoverSentence,
  parseHarnessSwitch,
  readEarlierPart,
} from './handover'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

const ids = { from: 'codex', to: 'opencode' }

describe('parseHarnessSwitch', () => {
  it('reads a finished handover with all it says', () => {
    expect(
      parseHarnessSwitch('harness_switch', {
        ...ids,
        state: 'done',
        now: 'opencode',
        old_agent: {
          name: 'Codex',
          model: { id: 'gpt-6-astra', name: 'GPT-6 Astra' },
          account: 'Work',
        },
        new_agent: { name: 'OpenCode', model: { id: 'big-pickle' } },
        earlier: {
          messages: 42,
          calls: 76,
          left_out: 6,
          before_entry_id: 'e_1f',
        },
      }),
    ).toEqual({
      ...ids,
      handover: {
        state: 'done',
        moved: true,
        now: 'opencode',
        oldAgent: {
          name: 'Codex',
          model: 'GPT-6 Astra',
          modelId: 'gpt-6-astra',
          account: 'Work',
        },
        newAgent: { name: 'OpenCode', modelId: 'big-pickle' },
        earlier: {
          messages: 42,
          calls: 76,
          leftOut: 6,
          beforeEntryId: 'e_1f',
        },
        leftBehind: [],
        approvalsEnded: false,
      },
    })
  })

  it('reads what stayed behind, without the kinds it does not know', () => {
    expect(
      parseHarnessSwitch('harness_switch', {
        from: 'iii',
        to: 'codex',
        state: 'handing_over',
        old_agent: { name: 'iii', profile: 'Reviewer' },
        left_behind: ['profile', 'moods', 'skills', 7],
        approvals_ended: true,
      })?.handover,
    ).toMatchObject({
      state: 'handing_over',
      oldAgent: { profile: 'Reviewer' },
      leftBehind: ['profile', 'skills'],
      approvalsEnded: true,
    })
  })

  it('knows a move that failed on the way from one that never left', () => {
    expect(
      parseHarnessSwitch('harness_switch', {
        ...ids,
        state: 'failed',
        now: 'opencode',
        reason: 'OpenCode is signed out.',
      })?.handover,
    ).toMatchObject({ moved: true, now: 'opencode' })
    expect(
      parseHarnessSwitch('harness_switch_failed', { ...ids, now: 'codex' })
        ?.handover,
    ).toMatchObject({ state: 'failed', moved: false, now: 'codex' })
    expect(
      parseHarnessSwitch('harness_switch_failed', { ...ids, state: 'failed' })
        ?.handover?.now,
    ).toBeUndefined()
  })

  it('knows only that the chat moved from an old, a copied and an unknown entry', () => {
    for (const data of [
      ids,
      { ...ids, message: 'The chat went from Codex to OpenCode.' },
      { ...ids, state: 'pondering' },
      { ...ids, state: 3 },
    ])
      expect(parseHarnessSwitch('harness_switch', data)).toEqual(ids)
  })

  it('survives missing and malformed fields', () => {
    expect(
      parseHarnessSwitch('harness_switch', {
        ...ids,
        state: 'done',
        old_agent: 'Codex',
        new_agent: null,
        earlier: { messages: 'many', calls: -1 },
        left_behind: 'skills',
      })?.handover,
    ).toMatchObject({
      earlier: { messages: 0, calls: 0, leftOut: 0 },
      leftBehind: [],
    })
    for (const data of [null, undefined, 'x', { from: 'codex' }])
      expect(parseHarnessSwitch('harness_switch', data)).toBeNull()
    expect(handoverSentence(null)).toBeUndefined()
  })
})

describe('readEarlierPart', () => {
  const call = vi.fn()
  beforeEach(() => {
    call.mockReset()
    vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  })

  it('asks for the text before the entry', async () => {
    call.mockResolvedValue({
      text: 'Person: hi',
      messages: 1,
      calls: 0,
      omitted: { count: 3 },
    })
    expect(await readEarlierPart('s-1', 'e_1f')).toEqual({
      text: 'Person: hi',
      cut: { messages: 1, calls: 0, leftOut: 3 },
    })
    expect(call).toHaveBeenCalledWith('harness::handoff::render', {
      session_id: 's-1',
      before_entry_id: 'e_1f',
    })
  })

  it('asks for the whole chat when no entry is named', async () => {
    call.mockResolvedValue({ text: 'Person: hi', messages: 1, calls: 0 })
    expect((await readEarlierPart('s-1'))?.cut?.messages).toBe(1)
    expect(call).toHaveBeenCalledWith('harness::handoff::render', {
      session_id: 's-1',
    })
  })

  it('answers null when nothing comes before it', async () => {
    call.mockResolvedValue(null)
    expect(await readEarlierPart('s-1', 'e_1f')).toBeNull()
  })
})
