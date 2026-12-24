// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from 'vitest'

const follow = vi.hoisted(() => vi.fn())
vi.mock('./follow-link', () => ({ followLink: follow }))

import { onEditorSettingsRequest } from './editor-settings-request'
import { scopedStorage } from './engine-storage'
import { setActiveEngine, upsertSavedEngine } from './engines'
import { openInEditor } from './open-in-editor'
import {
  DEFAULT_EDITOR,
  loadPreferredEditor,
  savePreferredEditor,
} from './preferred-editor'
import { saveSshHost } from './ssh-host'

const target = { path: '/work/orchard', kind: 'folder' } as const

beforeEach(() => {
  localStorage.clear()
  sessionStorage.clear()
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

  it('goes over SSH once a host is saved', () => {
    saveSshHost({ host: 'build-box' })
    openInEditor(target)
    expect(follow).toHaveBeenCalledExactlyOnceWith(
      'vscode://vscode-remote/ssh-remote+build-box/work/orchard?windowId=_blank',
    )
  })

  describe('on an engine elsewhere', () => {
    const asked = vi.fn()
    beforeEach(() => {
      asked.mockClear()
      upsertSavedEngine({
        id: 'engine-1',
        name: 'One',
        url: 'ws://build-box:49134',
        addedAt: 1,
      })
      setActiveEngine('engine-1')
    })

    it('asks where the files are instead of guessing', () => {
      const off = onEditorSettingsRequest(asked)
      openInEditor(target, 'zed')
      off()
      expect(asked).toHaveBeenCalledExactlyOnceWith({ target, editor: 'zed' })
      expect(follow).not.toHaveBeenCalled()
    })

    it('does not ask again once the answer was "this computer"', () => {
      const off = onEditorSettingsRequest(asked)
      saveSshHost(null)
      openInEditor(target)
      off()
      expect(asked).not.toHaveBeenCalled()
      expect(follow).toHaveBeenCalledOnce()
    })
  })
})
