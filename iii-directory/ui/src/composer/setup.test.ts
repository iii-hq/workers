import { describe, expect, it, vi } from 'vitest'
import setup from '../../page'

// page.tsx's other modules load the real console-ui package, which throws outside a console.
vi.mock('../configuration', () => ({ DirectoryConfigForm: () => null }))
vi.mock('../function-call', () => ({
  createDirectoryCallRenderer: () => ({}),
  createDirectoryWordsRenderer: () => ({}),
}))
vi.mock('../page', () => ({ DirectoryPage: () => null }))
vi.mock('../page/palette', () => ({ registerDirectoryPalette: () => {} }))
vi.mock('../search/search-card', () => ({ createSearchCallRenderer: () => ({}) }))
vi.mock('./profile-options', () => ({ createProfileOptionsControl: (host: unknown) => ({ host }) }))

describe('setup', () => {
  // Beside the agent picker; no label, so the console hides its row when it renders null.
  it('registers the profile-options composer control beside the agent picker, unlabeled', () => {
    const registerComposerControl = vi.fn()
    const host = {
      pages: { register: vi.fn() },
      functionCalls: { register: vi.fn() },
      configForms: { register: vi.fn() },
      chat: { registerTranscriptRenderer: vi.fn(), registerComposerControl },
    }
    setup(host as never)
    expect(registerComposerControl).toHaveBeenCalledOnce()
    expect(registerComposerControl).toHaveBeenCalledWith({ id: 'profile-options', placement: 'agent', render: { host } })
  })
})
