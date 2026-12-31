// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { scopedStorage } from './engine-storage'
import {
  removeSavedEngine,
  setActiveEngine,
  setConnectedEngine,
  setHomeEngineAddress,
  upsertSavedEngine,
} from './engines'
import {
  filesAreElsewhere,
  loadSshHost,
  parseSshHost,
  saveSshHost,
  sshHostText,
  suggestedSshHost,
} from './ssh-host'

beforeEach(() => {
  localStorage.clear()
  sessionStorage.clear()
  setHomeEngineAddress(undefined)
  setConnectedEngine(undefined)
})

const engine = (url: string) => {
  upsertSavedEngine({ id: 'engine-1', name: 'One', url, addedAt: 1 })
  setActiveEngine('engine-1')
}

describe('parseSshHost', () => {
  it('reads a name, a user and a port, as ssh does', () => {
    expect(parseSshHost(' build-box ')).toEqual({ host: 'build-box' })
    expect(parseSshHost('ada@10.0.0.7')).toEqual({
      user: 'ada',
      host: '10.0.0.7',
    })
    expect(parseSshHost('ada@build-box:2222')).toEqual({
      user: 'ada',
      host: 'build-box',
      port: 2222,
    })
  })

  it('refuses what could change the link, or read as an ssh option', () => {
    for (const text of [
      '',
      'a b',
      'box/../etc',
      'box?windowId=1',
      'box#x',
      'box%2Fetc',
      'ssh://box',
      'a@b@c',
      '@box',
      'ada@',
      '-oProxyCommand=x',
      '-l@box',
      'box:0',
      'box:70000',
      'box:x',
      'ada:secret@box',
      '[::1]',
      'bóx',
      'x'.repeat(300),
    ]) {
      expect(parseSshHost(text), text).toBeNull()
    }
  })

  it('writes back what it read', () => {
    for (const text of ['build-box', 'ada@build-box', 'ada@build-box:2222']) {
      const host = parseSshHost(text)
      expect(host && sshHostText(host)).toBe(text)
    }
  })
})

describe('the saved host', () => {
  it('tells never asked from "this computer"', () => {
    expect(loadSshHost()).toBeUndefined()
    saveSshHost(null)
    expect(loadSshHost()).toBeNull()
    saveSshHost({ host: 'build-box', user: 'ada' })
    expect(loadSshHost()).toEqual({ host: 'build-box', user: 'ada' })
  })

  it('counts a stored value that does not parse as never asked', () => {
    saveSshHost({ host: 'build-box' })
    localStorage.setItem(localStorage.key(0) ?? '', 'box/../etc')
    expect(loadSshHost()).toBeUndefined()
  })

  it('asks again when the same page serves an engine somewhere else', () => {
    setHomeEngineAddress('ws://build-box:49134')
    saveSshHost({ host: 'build-box' })
    expect(loadSshHost()).toEqual({ host: 'build-box' })
    setHomeEngineAddress('ws://other-box:49134')
    expect(loadSshHost()).toBeUndefined()
    setHomeEngineAddress('ws://127.0.0.1:49134')
    expect(loadSshHost()).toBeUndefined()
    setHomeEngineAddress('ws://build-box:49134')
    expect(loadSshHost()).toEqual({ host: 'build-box' })
  })

  it('is each engine’s own', () => {
    saveSshHost({ host: 'build-box' })
    const key = localStorage.key(0) ?? ''
    expect(localStorage.getItem(key)).toBe('build-box')
    const other = scopedStorage(localStorage, 'iii-engine:engine-1:')
    expect(other.getItem(key)).toBeNull()
  })

  it('is not that of another engine on this computer, such as a tunnel', () => {
    setHomeEngineAddress('ws://localhost:50000')
    saveSshHost({ host: 'build-box' })
    setHomeEngineAddress('ws://localhost:49134')
    expect(loadSshHost()).toBeUndefined()
  })
})

describe('where the engine is', () => {
  it('is here for a page from localhost, with nothing to suggest', () => {
    expect(filesAreElsewhere()).toBe(false)
    expect(suggestedSshHost()).toBeNull()
  })

  it('is elsewhere for an engine on another host, which it suggests', () => {
    engine('ws://build-box.example:49134')
    expect(filesAreElsewhere()).toBe(true)
    expect(suggestedSshHost()).toBe('build-box.example')
  })

  it('is elsewhere for a console on this computer whose engine is not', () => {
    setHomeEngineAddress('ws://build-box.example:49134')
    expect(filesAreElsewhere()).toBe(true)
    expect(suggestedSshHost()).toBe('build-box.example')
  })

  it('is the page’s host for an engine beside a console elsewhere', () => {
    vi.stubGlobal('location', new URL('https://console.example/ade'))
    setHomeEngineAddress('ws://127.0.0.1:49134')
    expect(filesAreElsewhere()).toBe(true)
    expect(suggestedSshHost()).toBe('console.example')
    vi.unstubAllGlobals()
  })

  it('stays with the engine this page is on when another tab removes it', () => {
    const url = 'ws://build-box.example:49134'
    engine(url)
    setConnectedEngine({ id: 'engine-1', name: 'One', url, addedAt: 1 })
    removeSavedEngine('engine-1')
    expect(filesAreElsewhere()).toBe(true)
    expect(suggestedSshHost()).toBe('build-box.example')
  })

  it('goes by a picked engine, not by the console’s own', () => {
    setHomeEngineAddress('ws://build-box.example:49134')
    engine('ws://127.0.0.1:49134')
    expect(filesAreElsewhere()).toBe(false)
  })

  it('suggests nothing for an address ssh does not take', () => {
    setHomeEngineAddress('ws://[2001:db8::7]:49134')
    expect(filesAreElsewhere()).toBe(true)
    expect(suggestedSshHost()).toBeNull()
  })

  it('suggests nothing for a cloud computer: its address is no SSH host', () => {
    engine('wss://one.iii.cloud')
    expect(filesAreElsewhere()).toBe(true)
    expect(suggestedSshHost()).toBeNull()
  })
})
