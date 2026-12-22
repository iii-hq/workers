import { expect, it } from 'vitest'
import { commandOf } from './board-data'

it('History counts what stopped with something else, when the command has it saved', () => {
  const stopped = (counts?: object) => commandOf({ command_id: 'c', action: 'stop', status: 'completed', created_at: 1, preview: counts && { counts } })?.counts?.stopped
  expect(stopped({ will_apply: 2, stops_with: 1 })).toBe(3)
  expect(stopped({ will_apply: 2 })).toBe(2)
  // The machine saves the preview's id and hash alone: no number is made up.
  expect(stopped()).toBeUndefined()
})
