import { expect, it } from 'vitest'
import { byWord, commandOf } from './board-data'

it('History counts what stopped with something else, when the command has it saved', () => {
  const stopped = (counts?: object) => commandOf({ command_id: 'c', action: 'stop', status: 'completed', created_at: 1, preview: counts && { counts } })?.counts?.stopped
  expect(stopped({ will_apply: 2, stops_with: 1 })).toBe(3)
  expect(stopped({ will_apply: 2 })).toBe(2)
  // The machine saves the preview's id and hash alone: no number is made up.
  expect(stopped()).toBeUndefined()
})

it('History says what the person disconnected and who was waiting there, not that they refused them (D-81)', () => {
  const cut = (...who: string[]) => commandOf({ command_id: 'c', action: 'channel.disconnect', status: 'completed', created_at: 1, target: { id: 'telegram', closed: who.map((w) => ({ who: w })) } })
  expect(cut()).toMatchObject({ word: 'Disconnected Telegram', detail: null })
  expect(cut('Bob (@bob)')?.detail).toBe('Bob (@bob) was waiting for your answer. That request closed with it.')
  expect(cut('Bob (@bob)', '#ops')?.detail).toBe('Bob (@bob) and #ops were waiting for your answer. Those requests closed with it.')
  expect(cut('a', 'b', 'c', 'd', 'e')?.detail).toBe('a, b, c and 2 more were waiting for your answer. Those requests closed with it.')
})

it('History says who answered and from where, as Attention does (D-141)', () => {
  const by = (origin: string, id?: string, person?: string) => {
    const command = commandOf({ command_id: 'c', action: 'approve', status: 'completed', created_at: 1, origin, authority: { actor: { id, person } } })
    return command && byWord(command)
  }
  expect(by('local', 'local')).toBe('by you')
  expect(by('cloud', 'u1')).toBe('by you · iii cloud')
  expect(by('channel', 'slack')).toBe('in Slack')
  expect(by('channel', 'slack', '@bob')).toBe('by @bob · Slack')
  expect(by('agent')).toBe('by an agent')
})
