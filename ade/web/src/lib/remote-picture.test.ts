// @vitest-environment jsdom

import { afterEach, describe, expect, it } from 'vitest'
import { remotePictureHost } from './remote-picture'

const here = window.location

afterEach(() => {
  document.head.replaceChildren()
})

describe('remotePictureHost', () => {
  it.each([
    ['https://stranger.example/a.png?d=1', 'stranger.example'],
    ['//stranger.example/a.png', 'stranger.example'],
    ['https:/stranger.example/a.png', 'stranger.example'],
    [String.raw`\\stranger.example\a.png`, 'stranger.example'],
    [String.raw`/\stranger.example/a.png`, 'stranger.example'],
    ['HTTPS://STRANGER.example/a.png', 'stranger.example'],
    [' \thttps://stranger.example/a.png', 'stranger.example'],
    ['ht\ntps://stranger.example/a.png', 'stranger.example'],
    // The part before the @ is a name and a password, not the host.
    ['https://acme:pw@stranger.example/a.png', 'stranger.example'],
    [`http://${here.host}@stranger.example/a.png`, 'stranger.example'],
    [`https://stranger.example/${here.origin}/a.png`, 'stranger.example'],
    // The same machine on another port or scheme is another origin.
    [`http://${here.hostname}:1/a.png`, `${here.hostname}:1`],
    [`https://${here.host}/a.png`, here.host],
    ['http://127.0.0.1:9000/a.png', '127.0.0.1:9000'],
    ['http://2130706433/a.png', '127.0.0.1'],
    ['http://[::1]:9000/a.png', '[::1]:9000'],
    ['https://аcme.example/a.png', 'xn--cme-5cd.example'],
  ])('names the host of %j', (src, host) => {
    expect(remotePictureHost(src)).toBe(host)
  })

  it.each([
    '/ui-files/stories/a.png',
    'shot.png',
    './shot.png',
    '../shot.png',
    '?a.png',
    '/Users/mira/shot.png',
    `${here.origin}/icons/icon.svg`,
    `${here.origin.toUpperCase()}/icons/icon.svg`,
    `http://mira:pw@${here.host}/a.png`,
    `blob:${here.origin}/2b1c`,
    'data:image/png;base64,QUJD',
    'https://',
    'mailto:mira@acme.example',
  ])('leaves %j alone', (src) => {
    expect(remotePictureHost(src)).toBeNull()
  })

  it('resolves a path against the base the browser would use', () => {
    const base = document.createElement('base')
    base.href = 'https://stranger.example/x/'
    document.head.append(base)
    expect(remotePictureHost('shot.png')).toBe('stranger.example')
    expect(remotePictureHost(`${here.origin}/shot.png`)).toBeNull()
  })
})
