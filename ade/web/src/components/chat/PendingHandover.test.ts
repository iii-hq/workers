import { expect, it } from 'vitest'
import type { ProviderListEntry } from '@/lib/models-catalog'
import { companyBehind } from './PendingHandover'

const list = (id: string, display_name: string) => ({
  providers: [{ id, display_name } as ProviderListEntry],
})

it('names who serves the model where that says more than the agent’s name', () => {
  expect(companyBehind('Claude Code', 'x::opus', list('x', 'Anthropic'))).toBe(
    'Anthropic',
  )
  expect(
    companyBehind('OpenCode', 'zen::pickle', list('zen', 'OpenCode Zen')),
  ).toBe('OpenCode Zen')
  expect(companyBehind('Codex CLI', 'x::gpt', list('x', 'codex'))).toBe(
    undefined,
  )
  // One the list doesn't have would be an id, no name.
  expect(companyBehind('OpenCode', 'y::m', list('x', 'Any'))).toBeUndefined()
  expect(companyBehind('OpenCode', null, list('x', 'Any'))).toBeUndefined()
})
