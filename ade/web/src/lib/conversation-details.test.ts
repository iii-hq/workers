import { describe, expect, it } from 'vitest'
import {
  ACCOUNT_DEFAULT,
  applyPatchToMetadata,
  buildDetailsPatch,
  claudeAccountOf,
  detailsDraftOf,
} from './conversation-details'

const base = {
  title: 'Webhook retries',
  // A chat from before descriptions went: what it stored stays as it is.
  sessionMetadata: {
    description_history: [{ text: 'Reading the code', by: 'agent', at_ms: 50 }],
  } as Record<string, unknown>,
}

describe('Conversation details: the one patch-meta of a Save (§1.3.5)', () => {
  it('writes nothing when nothing changed', () => {
    expect(buildDetailsPatch(base, detailsDraftOf(base))).toBeNull()
  })

  it('a new name sets title_manual', () => {
    const patch = buildDetailsPatch(base, {
      ...detailsDraftOf(base),
      title: '  Retries  ',
    })
    expect(patch).toEqual({
      title: 'Retries',
      set: { title_manual: true },
      unset: [],
    })
  })

  it('applies a patch to a metadata map (the set-meta fallback)', () => {
    expect(
      applyPatchToMetadata({ a: 1, b: 2 }, { set: { c: 3 }, unset: ['b'] }),
    ).toEqual({ a: 1, c: 3 })
  })
})

describe('Conversation details: the Claude Code account (§4.3.5)', () => {
  it('leaves claude_account alone until the row is changed', () => {
    const pinned = {
      ...base,
      sessionMetadata: { ...base.sessionMetadata, claude_account: 'personal' },
    }
    expect(claudeAccountOf(pinned.sessionMetadata)).toBe('personal')
    expect(claudeAccountOf(base.sessionMetadata)).toBe(ACCOUNT_DEFAULT)
    expect(detailsDraftOf(pinned).claudeAccount).toBeUndefined()
    expect(buildDetailsPatch(pinned, detailsDraftOf(pinned))).toBeNull()
    expect(
      buildDetailsPatch(pinned, {
        ...detailsDraftOf(pinned),
        claudeAccount: 'personal',
      }),
    ).toBeNull()
  })

  it('pins an account, follows the global, or goes back to the project', () => {
    const pinned = {
      ...base,
      sessionMetadata: { ...base.sessionMetadata, claude_account: 'personal' },
    }
    expect(
      buildDetailsPatch(base, {
        ...detailsDraftOf(base),
        claudeAccount: 'work',
      }),
    ).toEqual({ set: { claude_account: 'work' }, unset: [] })
    expect(
      buildDetailsPatch(pinned, {
        ...detailsDraftOf(pinned),
        claudeAccount: 'global',
      }),
    ).toEqual({ set: { claude_account: 'global' }, unset: [] })
    expect(
      buildDetailsPatch(pinned, {
        ...detailsDraftOf(pinned),
        claudeAccount: ACCOUNT_DEFAULT,
      }),
    ).toEqual({ set: {}, unset: ['claude_account'] })
  })
})

describe('Conversation details: Auto-compact (§3.3.4)', () => {
  const own = {
    ...base,
    sessionMetadata: {
      ...base.sessionMetadata,
      autocompact: { mode: 'tokens', tokens: 600_000 },
    },
  }

  it('leaves autocompact alone when the row did not change', () => {
    expect(
      buildDetailsPatch(base, {
        ...detailsDraftOf(base),
        autocompact: { mode: 'inherit' },
      }),
    ).toBeNull()
    expect(
      buildDetailsPatch(own, {
        ...detailsDraftOf(own),
        autocompact: { mode: 'tokens', tokens: 600_000 },
      }),
    ).toBeNull()
  })

  it('sets a size or off, and the inherited choice removes the key', () => {
    expect(
      buildDetailsPatch(base, {
        ...detailsDraftOf(base),
        autocompact: { mode: 'tokens', tokens: 160_000 },
      }),
    ).toEqual({
      set: { autocompact: { mode: 'tokens', tokens: 160_000 } },
      unset: [],
    })
    expect(
      buildDetailsPatch(own, {
        ...detailsDraftOf(own),
        autocompact: { mode: 'off' },
      }),
    ).toEqual({ set: { autocompact: { mode: 'off' } }, unset: [] })
    expect(
      buildDetailsPatch(own, {
        ...detailsDraftOf(own),
        autocompact: { mode: 'inherit' },
      }),
    ).toEqual({ set: {}, unset: ['autocompact'] })
  })
})
