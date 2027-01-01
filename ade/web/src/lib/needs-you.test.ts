import { describe, expect, it } from 'vitest'
import type { PendingApprovalRecord } from '@/types/iii-agent-event'
import { approvalQuestion, needsYouBySession } from './needs-you'

const held = (
  patch: Partial<PendingApprovalRecord> = {},
): PendingApprovalRecord => ({
  function_call_id: 'call',
  function_id: 'shell::exec',
  session_id: 's1',
  turn_id: 't1',
  arguments_excerpt: { command: 'npm', args: ['test'], cwd: '/p/api/' },
  pending_at: 2,
  expires_at: 0,
  ...patch,
})

describe('approvalQuestion', () => {
  it('says the command and its folder', () => {
    expect(approvalQuestion(held())).toBe('Run npm test in api?')
  })
  it('reads a command written on several lines as one', () => {
    expect(
      approvalQuestion(
        held({ arguments_excerpt: { command: 'npm test \\\n  --run' } }),
      ),
    ).toBe('Run npm test \\ --run?')
  })
  it('names the folder an agent wants into', () => {
    expect(
      approvalQuestion(
        held({
          kind: 'filesystem_access',
          access_request: {
            requested_root: '/p/shared',
            attempted_path: '/p/shared/a',
            error_code: 'S215',
          },
        }),
      ),
    ).toBe('Allow access to shared?')
  })
  it('names the function when the call is no command', () => {
    expect(
      approvalQuestion(
        held({ function_id: 'github::pr::merge', arguments_excerpt: null }),
      ),
    ).toBe('Allow github::pr::merge?')
  })
})

describe('needsYouBySession', () => {
  it('shows a chat’s oldest held call before its question', () => {
    const found = needsYouBySession(
      [
        held({ pending_at: 9, arguments_excerpt: { cmd: 'ls' } }),
        held({ pending_at: 1 }),
      ],
      [{ session_id: 's1', questions: [{ question: 'Which one?' }] }],
    )
    expect(found.get('s1')).toEqual({
      kind: 'approval',
      text: 'Run npm test in api?',
    })
  })
  it('tells the chat that started a sub-agent, unless it asks for itself', () => {
    const child = held({
      session_id: 'child',
      pending_at: 1,
      arguments_excerpt: { cmd: 'ls' },
      session_metadata: { parent_session_id: 's1' },
    })
    expect(needsYouBySession([child], []).get('s1')?.text).toBe('Run ls?')
    expect(needsYouBySession([child, held()], []).get('s1')?.text).toBe(
      'Run npm test in api?',
    )
  })
  it('leaves out a question it cannot read', () => {
    expect(needsYouBySession([], [{ session_id: 's1' }]).size).toBe(0)
  })
})
