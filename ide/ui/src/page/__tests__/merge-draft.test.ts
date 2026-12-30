import { describe, expect, it } from 'vitest'
import { draftFor, keptDraft } from '../WorktreeForms'

const written = { path: 'branch:shop', squash: true, message: 'Fix the checkout', typed: true }
const suggested = { path: 'branch:shop', squash: true, message: 'Merge branch shop' }

describe('a merge message in the branch and worktree menus', () => {
  it('stays when the menu closes, if somebody wrote it', () => {
    expect(keptDraft(written)).toBe(written)
    expect(keptDraft(suggested)).toBeNull()
    expect(keptDraft(null)).toBeNull()
  })

  it('is there again for its own row, and only there', () => {
    expect(draftFor('branch:shop')(written)).toBe(written)
    expect(draftFor('branch:blog')(written)).toEqual({ path: 'branch:blog', squash: true, message: '' })
    expect(draftFor('branch:shop')(suggested)).toEqual({ path: 'branch:shop', squash: true, message: '' })
  })
})
