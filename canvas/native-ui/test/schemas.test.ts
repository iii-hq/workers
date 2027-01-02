/** The worker in memory is only worth something if it says what the real one says. */
import { describe, expect, it } from 'vitest'
import { madeUp, refusal } from './schemas'
import { answer, NOW, SAO_PAULO, world } from './world'

describe('the worker in memory', () => {
  it('is held to the schemas of the worker', () => {
    expect(refusal('canvas::get', { canvas_id: 'checkout', viewer_timezone: SAO_PAULO })).toBe('')
    expect(refusal('canvas::get', { id: 'checkout' })).toBe(
      'canvas::get.canvas_id is missing; canvas::get.id is not a field',
    )
    expect(refusal('canvas::notes::send', { canvas_id: 7 })).toMatch(/canvas_id is number, not string/)
    expect(madeUp('canvas::on-change', { canvas_id: 'checkout', what: 'deleted' })).not.toBe('')
    const said = answer(world(), 'canvas::get', { canvas_id: 'checkout' }, NOW) as { boards: object[] }
    expect(madeUp('canvas::get', said)).toBe('')
    expect(madeUp('canvas::get', { ...said, boards: [{ ...said.boards[0], colour: 'red' }] })).toMatch(
      /boards\[0\]\.colour is not a field/,
    )
  })
})
