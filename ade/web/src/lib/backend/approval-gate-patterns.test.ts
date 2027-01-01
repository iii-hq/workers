import { describe, expect, it } from 'vitest'
import type { JsonValue } from '@/pages/Configuration/tabs/WorkersTab/api'
import {
  exactEntry,
  globCovers,
  readableRules,
  stops,
} from './approval-gate-patterns'

describe('globCovers', () => {
  it.each([
    ['mail::send', 'mail::send', true],
    ['mail::send', 'mail::sender', false],
    ['mail::*', 'mail::send', true],
    ['*::send', 'mail::send', true],
    ['m*l::s*d', 'mail::send', true],
    ['mail::*', 'email::send', false],
    ['a.b::*', 'axb::c', false],
    ['a+(b)::?', 'a+(b)::?', true],
  ])('%s, %s: %s', (pattern, id, covers) =>
    expect(globCovers(pattern, id)).toBe(covers),
  )
})

describe('stops', () => {
  const onLaptop = { functionId: 'mail::send', namespace: 'laptop' }
  const nowhere = { functionId: 'mail::send' }
  it.each([
    ['mail::*', onLaptop, true],
    ['laptop/mail::*', onLaptop, true],
    ['desk/mail::*', onLaptop, false],
    // No namespace named: it may be that one.
    ['desk/mail::*', nowhere, true],
    ['laptop::mail::*', onLaptop, true],
    ['laptop::mail::*', nowhere, false],
    // biome-ignore lint/suspicious/noTemplateCurlyInString: a stored environment template
    ['${ASK_FOR}', nowhere, true],
    ['bank::*', onLaptop, false],
  ])('%s', (pattern, call, stopped) =>
    expect(stops(pattern, call)).toBe(stopped),
  )
})

describe('exactEntry', () => {
  it('names the function alone', () => {
    expect(exactEntry('mail::send')).toBe('mail::send')
    expect(exactEntry('mail::send', 'laptop')).toBe('laptop/mail::send')
    expect(exactEntry('openai-codex::codex/gpt')).toBe(
      'openai-codex::codex/gpt',
    )
  })

  it.each([
    'mail::*',
    'mail::s?nd',
    'mail::[s]end',
    'mail::{send}',
    'mail:: send',
    '!mail::send',
    'mail::send!',
    '/mail::send',
    'laptop/mail::send',
    'peer::laptop::send',
    'hub::send',
    '',
  ])('gives nothing for %s', (id) => expect(exactEntry(id)).toBeNull())

  it.each(['lap*', 'a b', 'a/b', 'a:b', '!a'])(
    'gives nothing in the namespace %s',
    (namespace) => expect(exactEntry('mail::send', namespace)).toBeNull(),
  )
})

describe('readableRules', () => {
  it('takes every form the gate knows', () => {
    const rules: JsonValue[] = [
      '!approval::*',
      'laptop/shell::*',
      { function: 'a::b', action: 'allow', modes: ['auto'], rule_id: 'x' },
      { function: 'a::b', action: 'deny', args: { p: { equals: 1 } } },
      { function: 'a::b', action: 'deny', args: { p: { matches: '^x' } } },
      { function: 'a::b', action: 'deny', args: null, modes: null },
    ]
    expect(readableRules(rules)).toBe(rules)
    expect(readableRules([])).toEqual([])
  })

  it.each<[string, JsonValue | undefined]>([
    ['nothing stored', undefined],
    ['no list', { function: 'a::b', action: 'allow' }],
    ['a number', [1]],
    ['a lone !', ['!']],
    ['a leading slash', ['/a::b']],
    ['a glob as namespace', ['!*/a::b']],
    ['a doubled slash', ['laptop//a::b']],
    ['a namespace alone', ['laptop/']],
    ['an old mesh id', ['!peer::laptop::a::b']],
    ['an unknown key', [{ function: 'a', action: 'allow', arg: {} }]],
    ['an unknown action', [{ function: 'a', action: 'ask' }]],
    ['no function', [{ action: 'allow' }]],
    ['an empty function', [{ function: '', action: 'deny' }]],
    [
      'a rule id that is a number',
      [{ function: 'a', action: 'deny', rule_id: 1 }],
    ],
    ['an unknown mode', [{ function: 'a', action: 'deny', modes: ['yolo'] }]],
    [
      'modes that are no list',
      [{ function: 'a', action: 'deny', modes: 'auto' }],
    ],
    ['args that are a list', [{ function: 'a', action: 'deny', args: [] }]],
    [
      'an unknown constraint',
      [{ function: 'a', action: 'deny', args: { p: { is: 1 } } }],
    ],
    [
      'two constraints in one',
      [
        {
          function: 'a',
          action: 'deny',
          args: { p: { equals: 1, matches: 'x' } },
        },
      ],
    ],
  ])('refuses %s', (_, rules) => expect(readableRules(rules)).toBeNull())
})
