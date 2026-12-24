// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from 'vitest'

const follow = vi.hoisted(() => vi.fn())
vi.mock('./follow-link', () => ({ followLink: follow }))

import { scopedStorage } from './engine-storage'
import { openInEditor } from './open-in-editor'
import {
  DEFAULT_EDITOR,
  loadPreferredEditor,
  savePreferredEditor,
} from './preferred-editor'

const target = { path: '/work/orchard', kind: 'folder' } as const

beforeEach(() => {
  localStorage.clear()
  follow.mockClear()
})

describe('the preferred editor', () => {
  it('is VS Code until one is picked, and after a value it does not know', () => {
    expect(DEFAULT_EDITOR).toBe('vscode')
    expect(loadPreferredEditor()).toBe('vscode')
    localStorage.setItem('iii-preferred-editor', 'notepad')
    expect(loadPreferredEditor()).toBe('vscode')
  })

  it('stays picked', () => {
    savePreferredEditor('zed')
    expect(loadPreferredEditor()).toBe('zed')
  })

  it('is the same on every engine: it is about this computer', () => {
    savePreferredEditor('cursor')
    const other = scopedStorage(localStorage, 'iii-engine:engine-1:')
    expect(other.getItem('iii-preferred-editor')).toBe('cursor')
  })
})

describe('openInEditor', () => {
  it('opens the preferred editor when none is named', () => {
    savePreferredEditor('cursor')
    openInEditor(target)
    expect(follow).toHaveBeenCalledExactlyOnceWith(
      'cursor://file/work/orchard?windowId=_blank',
    )
  })

  it('opens the named editor and prefers it from then on', () => {
    openInEditor(target, 'zed')
    expect(follow).toHaveBeenCalledExactlyOnceWith('zed://file/work/orchard')
    expect(loadPreferredEditor()).toBe('zed')
  })
})
