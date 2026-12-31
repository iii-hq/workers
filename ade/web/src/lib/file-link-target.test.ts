// @vitest-environment jsdom
import { afterEach, describe, expect, it } from 'vitest'
import { SHARED_STORAGE_KEYS } from './engine-storage'
import { loadFileLinkTarget, saveFileLinkTarget } from './file-link-target'

afterEach(() => localStorage.clear())

describe('where file links open', () => {
  it('is the panel until the person picks the window', () => {
    expect(loadFileLinkTarget()).toBe('panel')
    saveFileLinkTarget('window')
    expect(loadFileLinkTarget()).toBe('window')
    saveFileLinkTarget('panel')
    expect(loadFileLinkTarget()).toBe('panel')
  })

  it('reads an unknown stored value as the default', () => {
    localStorage.setItem('iii-file-link-target', 'popup')
    expect(loadFileLinkTarget()).toBe('panel')
  })

  it("is the person's choice, the same on every engine", () => {
    expect(SHARED_STORAGE_KEYS.has('iii-file-link-target')).toBe(true)
  })
})
