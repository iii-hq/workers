import { describe, expect, it } from 'vitest'
import { harnessKey, harnessLogo } from './harness-marks'

describe('harness logos', () => {
  it('reads an ACP harness by its agent key', () => {
    expect(harnessKey('acp-claude')).toBe('claude')
    expect(harnessKey('codex')).toBe('codex')
  })

  it('ships each built-in agent’s own mark, in colour where it has one', () => {
    for (const id of [
      'acp-claude',
      'codex',
      'acp-gemini',
      'acp-devin',
      'acp-qwen',
      'acp-kiro',
      'acp-junie',
      'acp-antigravity',
      'acp-kimi',
    ]) {
      expect(harnessLogo(id)?.colour, id).toBe(true)
    }
    for (const id of ['acp-cursor', 'acp-opencode', 'acp-goose', 'acp-grok']) {
      expect(harnessLogo(id)?.colour, id).toBe(false)
    }
    // Codex is its own cloud, not OpenAI's knot.
    expect(harnessLogo('codex')?.svg).toContain('#fff')
    expect(harnessLogo('acp-copilot')).toBeDefined()
    expect(harnessLogo('acp-crow')).toBeUndefined()
  })
})
