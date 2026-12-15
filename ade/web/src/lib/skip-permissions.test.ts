import { describe, expect, it } from 'vitest'
import {
  CONFIRM_CANCEL,
  CONFIRM_SKIP,
  CONFIRM_TITLE,
  choiceLabel,
  confirmBody,
  parseClaudeCodeSettings,
  parseProjectSkipPermissions,
  SECTION_HELP,
  SECTION_TITLE,
  SKIP_SUBTITLE,
  SKIP_TITLE,
  skipPermissionsPatch,
} from './skip-permissions'

describe('the global setting (§1)', () => {
  it('reads claude_code, null on a harness without it (D8)', () => {
    expect(
      parseClaudeCodeSettings({ claude_code: { skip_permissions: true } }),
    ).toEqual({ skipPermissions: true })
    expect(
      parseClaudeCodeSettings({ claude_code: { skip_permissions: false } }),
    ).toEqual({ skipPermissions: false })
    // Present without the key, or with a value that isn't true: off.
    expect(parseClaudeCodeSettings({ claude_code: {} })).toEqual({
      skipPermissions: false,
    })
    expect(
      parseClaudeCodeSettings({ claude_code: { skip_permissions: 'yes' } }),
    ).toEqual({ skipPermissions: false })
    expect(parseClaudeCodeSettings({ descriptions: {} })).toBeNull()
    expect(parseClaudeCodeSettings({ claude_code: null })).toBeNull()
    expect(parseClaudeCodeSettings({ claude_code: [true] })).toBeNull()
    expect(parseClaudeCodeSettings(null)).toBeNull()
  })

  it('patches only claude_code.skip_permissions', () => {
    expect(skipPermissionsPatch(true)).toEqual({
      claude_code: { skip_permissions: true },
    })
    expect(skipPermissionsPatch(false)).toEqual({
      claude_code: { skip_permissions: false },
    })
  })
})

describe('the project setting (§2)', () => {
  it('reads the three modes; absent inherits, malformed asks (D10)', () => {
    expect(parseProjectSkipPermissions({ mode: 'on' })).toEqual({ mode: 'on' })
    expect(parseProjectSkipPermissions({ mode: 'off' })).toEqual({
      mode: 'off',
    })
    expect(parseProjectSkipPermissions({ mode: 'inherit' })).toEqual({
      mode: 'inherit',
    })
    // A record stored before the feature follows the global switch.
    expect(parseProjectSkipPermissions(undefined)).toEqual({ mode: 'inherit' })
    expect(parseProjectSkipPermissions(null)).toEqual({ mode: 'inherit' })
    // One that is there but can't be read fails closed: it asks.
    for (const malformed of [
      { mode: 'always' },
      { mode: 'ON' },
      { mode: true },
      {},
      'on',
      true,
      ['on'],
    ]) {
      expect(parseProjectSkipPermissions(malformed)).toEqual({ mode: 'off' })
    }
  })
})

describe('the words (§5)', () => {
  it("are the contract's copy", () => {
    expect(SKIP_TITLE).toBe('Skip permission prompts')
    expect(SKIP_SUBTITLE).toBe(
      "Claude Code runs with --dangerously-skip-permissions: it edits files, runs commands and uses tools without asking. Projects can override this. An agent's Claude Code sub-agents still ask.",
    )
    expect(CONFIRM_TITLE).toBe('Skip permission prompts?')
    expect(CONFIRM_CANCEL).toBe('Cancel')
    expect(CONFIRM_SKIP).toBe('Skip prompts')
    expect(SECTION_TITLE).toBe('Permission prompts')
    expect(SECTION_HELP).toBe(
      "Skip runs Claude Code with --dangerously-skip-permissions in this project's conversations.",
    )
  })

  it('scopes the confirmation to the default or to the project', () => {
    expect(confirmBody('global')).toBe(
      'Claude Code will edit files, run commands and use tools without asking you first, in every project that uses the default. Turn this on only for folders and tools you trust. Conversations already open switch at their next message.',
    )
    expect(confirmBody('project')).toBe(
      'Claude Code will edit files, run commands and use tools without asking you first, in this project. Turn this on only for folders and tools you trust. Conversations already open switch at their next message.',
    )
  })

  it('names the global value on the Default choice', () => {
    expect(choiceLabel('inherit', false)).toBe('Default (Ask)')
    expect(choiceLabel('inherit', true)).toBe('Default (Skip)')
    expect(choiceLabel('on', false)).toBe('Skip')
    expect(choiceLabel('off', true)).toBe('Ask')
  })
})
