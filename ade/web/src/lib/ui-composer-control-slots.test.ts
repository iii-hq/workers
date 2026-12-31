import { describe, expect, it, vi } from 'vitest'
import {
  CONSOLE_METADATA_KEYS,
  consoleMetadataPatch,
  metadataFor,
  patchSessionMetadata,
} from '@/hooks/use-conversations'
import type { Conversation } from '@/types/chat'
import { OWN_BAR_IDS } from './message-bar'
import type { RegisteredComposerControl } from './ui-slots'
import { getExtComposerControls, registerExtComposerControl } from './ui-slots'

function control(id: string, path: string): RegisteredComposerControl {
  return { id, path, scope: path.split('/')[0], render: () => null }
}

describe('composer control slot', () => {
  it('dedupes by id and restores a shadowed registration', () => {
    const offJudge = registerExtComposerControl(
      control('judge-provider', 'judge/page.js'),
    )
    const offOther = registerExtComposerControl(
      control('judge-provider', 'other/page.js'),
    )
    expect(getExtComposerControls().map((item) => item.path)).toEqual([
      'other/page.js',
    ])
    offOther()
    expect(getExtComposerControls().map((item) => item.path)).toEqual([
      'judge/page.js',
    ])
    offJudge()
    expect(getExtComposerControls()).toEqual([])
  })

  // Prevents: taking out the console's Permissions hides a worker's control.
  it.each(OWN_BAR_IDS)("leaves the console's own id %s to it", (id) => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {})
    const off = registerExtComposerControl(control(id, 'other/page.js'))
    expect(getExtComposerControls()).toEqual([])
    expect(warn).toHaveBeenCalledWith(expect.stringContaining(id))
    off()
    warn.mockRestore()
  })
})

describe('session metadata written by a composer control', () => {
  it('merges keys, removes undefined ones, and survives the console rewrite', () => {
    const stored = {
      judge_provider: 'typesafe',
      parent_session_id: 's1',
      model: 'm',
    }
    expect(patchSessionMetadata(stored, { judge_provider: 'semif' })).toEqual({
      ...stored,
      judge_provider: 'semif',
    })
    expect(patchSessionMetadata(stored, { judge_provider: undefined })).toEqual(
      {
        parent_session_id: 's1',
        model: 'm',
      },
    )
    // The console rebuilds its own keys on every write, so a control cannot
    // overwrite them, while its key rides along untouched.
    const conversation = {
      model: 'claude-opus-5-5',
      sessionMetadata: patchSessionMetadata(stored, {
        judge_provider: 'semif',
        model: 'hijack',
      }),
    } as unknown as Conversation
    const written = metadataFor(conversation)
    expect(written.judge_provider).toBe('semif')
    expect(written.model).toBe('claude-opus-5-5')
  })

  it('writes profile_args whole, keeps it on creation and sends it through patch-meta', () => {
    const next = patchSessionMetadata(
      { profile_args: { deepwork: { finish: 'pr' } } },
      {
        profile_args: {
          deepwork: { finish: 'pr' },
          workflow: { approve: 'on' },
        },
      },
    )
    expect(next.profile_args).toEqual({
      deepwork: { finish: 'pr' },
      workflow: { approve: 'on' },
    })
    expect(
      metadataFor({
        model: 'claude-opus-5-5',
        sessionMetadata: next,
      } as unknown as Conversation).profile_args,
    ).toEqual(next.profile_args)
    expect(
      consoleMetadataPatch(next, ['profile_args']).set.profile_args,
    ).toEqual(next.profile_args)
    expect(
      consoleMetadataPatch(
        patchSessionMetadata(next, { profile_args: undefined }),
        ['profile_args'],
      ).unset,
    ).toContain('profile_args')
    expect(CONSOLE_METADATA_KEYS).not.toContain('profile_args')
  })
})
