import { describe, expect, it } from 'vitest'
import { claudeCodePermissions, settingSkips } from './chat-permissions'

describe('settingSkips', () => {
  const project = (mode: unknown) => ({ skip_permissions: { mode } })
  it.each([
    ['no project follows the global switch', null, true, true],
    ['no project, switch off', null, false, false],
    ['a project that says so', project('on'), false, true],
    ['a project that asks', project('off'), true, false],
    ['a project that inherits', project('inherit'), true, true],
    ['a project from before the setting', {}, true, true],
    ['a mode nobody can read asks', project('later'), true, false],
    ['a project not loaded yet', undefined, true, null],
    ['a switch not loaded yet', null, null, null],
  ])('%s', (_, from, global, skips) => {
    expect(settingSkips(from, global)).toBe(skips)
  })
})

describe('claudeCodePermissions', () => {
  it.each([
    // Its worker's word and the setting: either is enough.
    ['bypassPermissions', false, 'Skips prompts', true],
    ['auto', true, 'Skips prompts', true],
    [null, true, 'Skips prompts', true],
    ['auto', false, 'Claude Code auto', false],
    ['default', false, 'Claude Code asks', false],
    ['acceptEdits', null, 'Accepts edits', false],
    ['plan', null, 'Plans only', false],
    ['dontAsk', null, 'Allowed only', false],
    // Nothing known, or a later mode: no claim either way.
    [null, null, 'Claude Code decides', false],
    ['somethingNew', false, 'Claude Code decides', false],
  ])('mode %s, skip setting %s: %s', (mode, skips, label, asksNothing) => {
    const note = claudeCodePermissions(mode, skips)
    expect(note).toMatchObject({ label, asksNothing })
    expect(note.description).toMatch(
      /^Manual, Auto and Full don't apply here\. Claude Code /,
    )
  })
})
