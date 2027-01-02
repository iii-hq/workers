import { describe, expect, it } from 'vitest'
import { branchDraftPath, draftFor, keptDraft } from '../merge-draft'

const written = { path: 'branch:shop', squash: true, message: 'Fix the checkout', typed: true }
const suggested = { path: 'branch:shop', squash: true, message: 'Merge branch shop' }

describe('a merge message in the branch menu', () => {
  it('stays when the menu closes, if somebody wrote it', () => {
    expect(keptDraft(written)).toBe(written)
    expect(keptDraft(suggested)).toBeNull()
    expect(keptDraft(null)).toBeNull()
  })

  it('is not there for a branch of the same name in another repository', () => {
    const shop = { ...written, path: branchDraftPath('/work/shop', 'dev') }
    expect(draftFor(branchDraftPath('/work/shop', 'dev'))(shop)).toBe(shop)
    expect(draftFor(branchDraftPath('/work/blog', 'dev'))(shop).message).toBe('')
  })

  it('is there again for its own row, and only there', () => {
    expect(draftFor('branch:shop')(written)).toBe(written)
    expect(draftFor('branch:blog')(written)).toEqual({ path: 'branch:blog', squash: true, message: '' })
    expect(draftFor('branch:shop')(suggested)).toEqual({ path: 'branch:shop', squash: true, message: '' })
  })
})
