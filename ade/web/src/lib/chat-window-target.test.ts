// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { becomeWindow, takeTargetAfterReload } from './chat-window-target'

beforeEach(() => sessionStorage.clear())

describe('what waits for the main window this one becomes', () => {
  it('is there once', async () => {
    // jsdom has no reload.
    vi.spyOn(console, 'error').mockImplementation(() => {})
    await becomeWindow('#/', { kind: 'dialog', dialog: 'new-chat' })
    expect(takeTargetAfterReload()).toEqual({
      kind: 'dialog',
      dialog: 'new-chat',
    })
    expect(takeTargetAfterReload()).toBeNull()
  })

  it('is nothing when it makes no sense', () => {
    for (const stored of [
      '{broken',
      'null',
      '{"kind":"chat"}',
      '{"kind":"dialog","dialog":"rm"}',
      '{"kind":"screen","screen":"nowhere"}',
    ]) {
      sessionStorage.setItem('iii-chat-window-next', stored)
      expect(takeTargetAfterReload()).toBeNull()
    }
  })
})
