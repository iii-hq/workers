import { describe, expect, it } from 'vitest'
import { approvalNote, approvalText } from './approval-note'

describe('approvalText', () => {
  it.each([
    ['browser:0a1b2c3d', 'Allowed, answered from: browser'],
    ['iii-cli:call', 'Allowed, answered from: terminal'],
    ['telegram-bot', 'Allowed, answered from: Telegram'],
    ['harness-tui-1f', 'Allowed, answered from: terminal client'],
    ['slack', 'Allowed, answered from: Slack'],
    ['slackish', 'Allowed, answered from: \u2068slackish\u2069'],
    ['a\u2069\u202eb\n', 'Allowed, answered from: \u2068ab\u2069'],
    [undefined, 'Allowed'],
  ])('says where %s answered from, never who', (by, text) => {
    expect(approvalText({ decision: 'allow', by })).toBe(text)
  })

  it('says a denial', () => {
    expect(approvalText({ decision: 'deny', by: 'iii-cli:call' })).toBe(
      'Denied, answered from: terminal',
    )
  })
})

describe('approvalNote', () => {
  it('reads the note and ignores anything else', () => {
    const approval = { decision: 'allow', by: 'iii-cli:call' }
    expect(approvalNote({ turn_id: 't', approval })).toEqual(approval)
    expect(approvalNote({ approval: { decision: 'deny', by: 7 } })).toEqual({
      decision: 'deny',
    })
    for (const approval of [undefined, 'allow', {}, { decision: 'maybe' }]) {
      expect(approvalNote({ approval })).toBeUndefined()
    }
    expect(approvalNote(undefined)).toBeUndefined()
  })

  it('names the function that let a call run without the person', () => {
    const note = approvalNote({ turn_id: 't', allowed_by: 'receipts::check' })
    expect(note && approvalText(note)).toBe(
      'Allowed by \u2068receipts::check\u2069',
    )
    expect(approvalNote({ allowed_by: 7 })).toBeUndefined()
  })
})
