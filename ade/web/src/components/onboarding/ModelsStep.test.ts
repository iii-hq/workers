import { describe, expect, it } from 'vitest'
import type { ProviderChoice } from '@/lib/onboarding/plan'
import {
  connectBlocker,
  draftsAfterConnect,
  preselected,
  resolveDraft,
} from './ModelsStep'

describe('drafts after Connect', () => {
  it('keeps every checkbox as the person left it and drops typed keys', () => {
    const before = new Map([
      ['claude-code', { selected: false }],
      [
        'anthropic',
        { selected: true, key: { mode: 'paste', value: 'sk-ant-x' } as never },
      ],
    ])
    const after = draftsAfterConnect(before)
    expect(after.get('claude-code')).toEqual({ selected: false })
    expect(after.get('anthropic')).toEqual({ selected: true })
  })

  it('a kept checkbox falls back to the default key input', () => {
    const fallback = { selected: true, key: { mode: 'detected' } as never }
    expect(resolveDraft({ selected: false }, fallback)).toEqual({
      selected: false,
      key: { mode: 'detected' },
    })
    expect(resolveDraft(undefined, fallback)).toBe(fallback)
  })
})

describe('preselected', () => {
  const codex = {
    kind: 'subscription',
    providerId: 'openai-codex',
    worker: 'provider-openai-codex',
    title: 'Codex',
    ready: false,
    installed: false,
    recommended: true,
    reason: 'signed in',
    modelCount: 0,
    provider: {} as never,
    tool: null,
    usable: true,
  } satisfies ProviderChoice

  it('checks a usable recommendation before anything is connected', () => {
    expect(preselected(codex, true)).toBe(true)
  })

  it('leaves it unchecked once a provider is connected, so Back and reopening never bring it back', () => {
    expect(preselected(codex, false)).toBe(false)
  })

  it('never checks a provider that already serves models, or one that is not signed in', () => {
    expect(preselected({ ...codex, ready: true }, true)).toBe(false)
    expect(preselected({ ...codex, usable: false }, true)).toBe(false)
  })
})

describe('connectBlocker', () => {
  const anthropic = {
    kind: 'key',
    providerId: 'anthropic',
    title: 'Anthropic',
  } as unknown as ProviderChoice
  const copilot = {
    kind: 'device',
    providerId: 'github-copilot',
    title: 'GitHub Copilot',
  } as unknown as ProviderChoice
  const claude = {
    kind: 'subscription',
    providerId: 'claude-code',
    title: 'Claude Code',
  } as unknown as ProviderChoice

  it('points at a ticked key that is empty or too short', () => {
    expect(
      connectBlocker({
        missingKey: { choice: anthropic, key: { mode: 'paste', value: '' } },
        nothingToDo: false,
      }),
    ).toEqual({
      text: 'Paste your Anthropic key to connect',
      target: 'anthropic',
    })
    expect(
      connectBlocker({
        missingKey: {
          choice: anthropic,
          key: { mode: 'paste', value: 'sk-ab' },
        },
        nothingToDo: false,
      })?.text,
    ).toBe('That Anthropic key looks too short')
  })

  it('names the sign-in a ticked provider still waits on', () => {
    expect(
      connectBlocker({ waitingSignIn: claude, nothingToDo: true }),
    ).toEqual({
      text: 'Sign in to Claude Code, then scan again',
      target: 'claude-code',
    })
    expect(
      connectBlocker({ waitingSignIn: copilot, nothingToDo: true })?.text,
    ).toBe('Finish signing in to GitHub Copilot')
  })

  it('asks for no scan of a Claude Code that is not installed', () => {
    const missing = { ...claude, tool: { installed: false } } as ProviderChoice
    expect(
      connectBlocker({ waitingSignIn: missing, nothingToDo: true }),
    ).toEqual({
      text: 'Finish setting up Claude Code',
      target: 'claude-code',
    })
  })

  it('asks for a tick when nothing is, and stays quiet when Connect can go', () => {
    expect(connectBlocker({ nothingToDo: true })).toEqual({
      text: 'Tick a provider to connect it',
    })
    expect(
      connectBlocker({ waitingSignIn: claude, nothingToDo: false }),
    ).toBeNull()
  })
})
