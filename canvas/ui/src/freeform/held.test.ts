import { describe, expect, it } from 'vitest'

import { heldPicture, isInline, opensInATab, webHost } from './held'

describe('isInline', () => {
  it.each([
    'data:image/png;base64,AA==',
    'DATA:image/png,x',
    ' data:image/png,x',
    'blob:http://127.0.0.1:3113/1',
  ])('has its bytes: %s', (url) => expect(isInline(url)).toBe(true))

  it.each([
    'https://stranger.example/a.png',
    'HTTPS://stranger.example/a.png?data:',
    '//stranger.example/a.png',
    'https:stranger.example/a.png',
    '/ui/canvas/a.png',
    'javascript:0',
    '',
  ])('has none: %s', (url) => expect(isInline(url)).toBe(false))
})

it('names the host of a web address only', () => {
  expect(webHost('https://data@stranger.example:8443/x')).toBe('stranger.example:8443')
  expect(webHost('javascript:alert(1)')).toBeNull()
  expect(webHost('')).toBeNull()
})

it('opens a site whose embed is a page with a script in a tab', () => {
  expect(opensInATab('gist.github.com')).toBe(true)
  expect(opensInATab('www.reddit.com')).toBe(true)
  expect(opensInATab('notx.com')).toBe(false)
  expect(opensInATab('www.youtube.com')).toBe(false)
})

it('draws a held picture with its host, from the address itself', () => {
  const drawing = heldPicture('https://stranger.example/a.png?d=<script>')
  expect(isInline(drawing)).toBe(true)
  const svg = decodeURIComponent(drawing)
  expect(svg).toContain('>stranger.example</text>')
  expect(svg).not.toContain('script')
  expect(decodeURIComponent(heldPicture('nothing'))).toContain('another place')
})
