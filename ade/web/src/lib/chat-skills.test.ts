import { expect, it, vi } from 'vitest'
import { chatSkills } from './chat-skills'
import type { ToolSwitches } from './tool-switches'

const off = (...names: string[]): ToolSwitches => ({
  skills: Object.fromEntries(names.map((name) => [name, false])),
  servers: {},
})

// Prevents: "Switch on" that leaves the skill off, or that turns it on for the
// projects it was not asked for.
it('switches on where the person is, with no more switches than it takes', () => {
  const write = vi.fn()
  const inChat = (project: ToolSwitches | null, general: ToolSwitches) =>
    chatSkills({ chatId: 'on', project, general, write })

  inChat(off('review'), off()).switchOn('kits/review', 'review')
  expect(write).toHaveBeenLastCalledWith({ skills: { review: null } }, 'review')
  inChat(off(), off('review')).switchOn('kits/review', 'review')
  expect(write).toHaveBeenLastCalledWith({ skills: { review: true } }, 'review')
  inChat(null, off('review')).switchOn('kits/review', 'review')
  expect(write).toHaveBeenLastCalledWith({ skills: { review: null } }, 'review')
  // It goes along with the draft, saved or not.
  expect(inChat(off('review'), off()).picked('kits/review')).toBe(true)
})

// Prevents: one use in a chat that counts in all the others.
it('keeps what was picked for one message to its chat', () => {
  const args = { project: off('review'), general: off(), write: () => {} }
  chatSkills({ ...args, chatId: 'here' }).useOnce('review')
  // Built anew at each change of the settings.
  expect(chatSkills({ ...args, chatId: 'here' }).picked('review')).toBe(true)
  expect(chatSkills({ ...args, chatId: 'there' }).picked('review')).toBe(false)
})
