// @vitest-environment jsdom
import { afterEach, describe, expect, it } from 'vitest'
import {
  loadScreenReaderLevel,
  saveScreenReaderLevel,
} from './screen-reader-level'

afterEach(() => localStorage.clear())

describe('screen reader level', () => {
  it('is status until the person picks another', () => {
    expect(loadScreenReaderLevel()).toBe('status')
    saveScreenReaderLevel('everything')
    expect(loadScreenReaderLevel()).toBe('everything')
  })

  it('reads an unknown stored value as the default', () => {
    localStorage.setItem('iii-screen-reader-level', 'shout')
    expect(loadScreenReaderLevel()).toBe('status')
  })
})
