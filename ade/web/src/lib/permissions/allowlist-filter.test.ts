import { describe, expect, it } from 'vitest'
import type { FunctionEntry } from '@/lib/functions'
import { filterAllowlistCandidates } from './allowlist-filter'

function entry(id: string): FunctionEntry {
  return { id, description: '' }
}

describe('filterAllowlistCandidates', () => {
  it('keeps the functions agents call (Tier 0)', () => {
    const input = [
      entry('shell::fs::ls'),
      entry('shell::fs::write'),
      entry('shell::exec'),
      entry('sandbox::create'),
      entry('fs::read'),
      entry('mytool::do_thing'),
    ]
    const out = filterAllowlistCandidates(input).map((e) => e.id)
    expect(out).toEqual(input.map((e) => e.id))
  })

  it('hides Tier 1 orchestration plumbing', () => {
    const input = [
      entry('state::set'),
      entry('state::get'),
      entry('session::ensure'),
      entry('session-tree::compactions'),
      entry('session-inbox::push'),
      entry('approval::resolve'),
      entry('approval::set_mode'),
      entry('iii::durable::publish'),
      entry('queue::publish'),
      entry('queue::enqueue'),
      entry('ui::subscribe'),
      entry('ui::session::event'),
    ]
    expect(filterAllowlistCandidates(input)).toEqual([])
  })

  it('hides Tier 2 runtime workers + provider workers', () => {
    const input = [
      entry('engine::echo'),
      entry('functions::list'),
      entry('directory::index'),
      entry('auth::status'),
      entry('provider-anthropic::stream'),
      entry('provider-openai::config'),
    ]
    expect(filterAllowlistCandidates(input)).toEqual([])
  })

  it('hides agent lifecycle events but keeps agent::call visible', () => {
    const input = [
      entry('agent::call'),
      entry('agent::before_function_call'),
      entry('agent::after_function_call'),
      entry('agent::turn_end'),
      entry('agent::run_start'),
    ]
    const out = filterAllowlistCandidates(input).map((e) => e.id)
    expect(out).toEqual(['agent::call'])
  })

  it('does not partial-match a prefix (e.g. authorize-* is NOT auth::)', () => {
    // sanity check the boundary: prefix match is on `auth::`, not `auth`,
    // so an unrelated namespace starting with the same word survives.
    const input = [entry('authorize::do_thing')]
    expect(filterAllowlistCandidates(input)).toHaveLength(1)
  })
})
