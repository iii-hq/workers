import { describe, expect, it } from 'vitest'
import { heldCallOf } from './held-calls'

const card = {
  session_id: 's1',
  question_id: 'lm_1',
  state: 'open',
  deliver_to: 'harness::limits',
  questions: [{ header: 'Permission' }],
  permission: {
    tool_use_id: 'fc_1',
    tool: 'shell::exec',
    plain: 'Call shell::exec on laptop',
    details: { input: '{"command":"npm"}', truncated: false },
    choices: [
      { label: 'Allow once', kind: 'allow_once' },
      { label: 'Always allow this here', kind: 'allow_always' },
      { label: 'Deny', kind: 'deny' },
    ],
  },
}

describe('heldCallOf', () => {
  it('reads the call an open card of the harness asks about', () => {
    expect(heldCallOf(card)).toEqual({
      id: 'fc_1',
      held: {
        sessionId: 's1',
        questionId: 'lm_1',
        header: 'Permission',
        functionId: 'shell::exec',
        what: 'Call shell::exec on laptop',
        input: '{"command":"npm"}',
        truncated: false,
        allow: 'Allow once',
        deny: 'Deny',
        always: 'Always allow this here',
      },
    })
  })

  it('has no always where the card offers none', () => {
    const choices = card.permission.choices.filter(
      (choice) => choice.kind !== 'allow_always',
    )
    const once = { ...card, permission: { ...card.permission, choices } }
    expect(heldCallOf(once)?.held).not.toHaveProperty('always')
  })

  it('counts a request as cut unless the card says that it is whole', () => {
    const cut = (details: unknown) =>
      heldCallOf({
        ...card,
        permission: { ...card.permission, details } as typeof card.permission,
      })?.held.truncated
    expect(cut({ input: '{}', truncated: true })).toBe(true)
    expect(cut({ input: '{}' })).toBe(true)
    expect(cut(undefined)).toBe(true)
  })

  it('leaves questions, settled cards and other workers’ cards alone', () => {
    const { permission: _, ...question } = card
    expect(heldCallOf(question)).toBeNull()
    expect(heldCallOf({ ...card, state: 'answered' })).toBeNull()
    expect(heldCallOf({ ...card, deliver_to: 'claude-code' })).toBeNull()
    expect(heldCallOf({ ...card, deliver_to: undefined })).toBeNull()
  })
})
