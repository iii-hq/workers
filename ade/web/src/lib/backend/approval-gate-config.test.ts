import { describe, expect, it } from 'vitest'
import type { JsonValue } from '@/pages/Configuration/tabs/WorkersTab/api'
import {
  autoAllowSeedFromRules,
  deriveFunctionPolicy,
} from './approval-gate-config'

describe('approval-gate-config', () => {
  it('extracts auto-scoped allow rules as the seed allowlist', () => {
    expect(
      autoAllowSeedFromRules([
        { function: 'state::get', action: 'allow', modes: ['auto'] },
        { function: 'shell::run', action: 'allow' },
        '!approval::*',
      ]),
    ).toEqual(['state::get'])
  })

  it.each([[['auto']], [['auto', 'full']]])(
    'lists only auto-scoped allow rules without argument limits (%j)',
    (modes) => {
      const rule = (name: string, extra: Record<string, JsonValue>) => ({
        function: name,
        action: 'allow',
        modes,
        ...extra,
      })
      expect(
        autoAllowSeedFromRules([
          rule('a::limited', { args: { cmd: { matches: '^ls' } } }),
          // What the gate cannot read may be a limit.
          rule('b::misspelled', { arg: { cmd: { matches: '^ls' } } }),
          rule('c::list', { args: [] }),
          rule('d::scalar', { args: true }),
          // What the gate reads as no limit.
          rule('e::null', { args: null }),
          rule('f::empty', { args: {}, rule_id: 'f' }),
        ]),
      ).toEqual(['e::null', 'f::empty'])
    },
  )

  it('derives harness deny globs from deployment rules', () => {
    expect(
      deriveFunctionPolicy([
        { function: 'shell::run', action: 'deny' },
        '!state::set',
      ]),
    ).toEqual({
      allow: ['*'],
      deny: [
        'approval::*',
        'configuration::ensure',
        'configuration::register',
        'shell::run',
        'shell::workspace::*',
        'state::set',
      ],
      expose: 'agent_call',
    })
  })

  it('keeps the structural floor in lockstep with the fallback policy', () => {
    const deny = deriveFunctionPolicy([]).deny

    expect(deny).toEqual([
      'approval::*',
      'configuration::ensure',
      'configuration::register',
      'shell::workspace::*',
    ])
    expect(deny).not.toContain('configuration::*')
    expect(deny).not.toContain('configuration::get')
    expect(deny).not.toContain('configuration::set')
  })

  it.each([
    ['shorthand', '!configuration::get'],
    ['structured', { function: 'configuration::get', action: 'deny' }],
  ])('preserves an explicit %s deny for configuration::get', (_, rule) => {
    expect(deriveFunctionPolicy([rule]).deny).toContain('configuration::get')
  })

  it.each([
    ['shorthand', '!configuration::set'],
    ['structured', { function: 'configuration::set', action: 'deny' }],
  ])('preserves an explicit %s deny for configuration::set', (_, rule) => {
    expect(deriveFunctionPolicy([rule]).deny).toContain('configuration::set')
  })
})
