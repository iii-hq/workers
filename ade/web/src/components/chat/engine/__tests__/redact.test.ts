import { describe, expect, it } from 'vitest'
import {
  FIRST_PARTY_RENDERERS,
  rawRedactor,
} from '@/components/function-call/renderer-registry'

const IP = '100.64.0.7'
const workers = {
  workers: [
    { id: 'w1', name: 'state', ip_address: IP },
    { id: 'w2', name: 'queue', ip_address: null },
  ],
}

describe('the raw pane of an engine call', () => {
  for (const id of ['engine::workers::list', 'engine::workers::info'])
    it(`has no worker’s IP address in it: ${id}`, () => {
      const redact = rawRedactor(FIRST_PARTY_RENDERERS, id)
      for (const output of [
        workers,
        JSON.stringify(workers),
        JSON.stringify(workers, null, 2),
        { content: [{ type: 'text', text: JSON.stringify(workers) }] },
        JSON.stringify({ text: JSON.stringify(workers) }),
      ]) {
        const raw = JSON.stringify(redact?.(output))
        expect(raw).not.toContain(IP)
        expect(raw).toContain('[covered]')
        expect(raw).toContain('queue')
      }
    })

  it('leaves everything else as it is, and the answer itself untouched', () => {
    const redact = rawRedactor(FIRST_PARTY_RENDERERS, 'engine::workers::list')
    expect(redact?.(workers)).toEqual({
      workers: [
        { id: 'w1', name: 'state', ip_address: '[covered]' },
        { id: 'w2', name: 'queue', ip_address: null },
      ],
    })
    expect(workers.workers[0].ip_address).toBe(IP)
    // The function's own schema names the field too.
    const schema = { properties: { ip_address: { type: 'string' } } }
    expect(redact?.(schema)).toEqual(schema)
    const loop: Record<string, unknown> = { ip_address: IP }
    loop.self = loop
    expect(redact?.(loop)).toEqual({
      ip_address: '[covered]',
      self: '[circular]',
    })
  })
})
