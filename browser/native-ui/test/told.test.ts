/** What goes to the Chat of a page's address: enough to know the page, and nothing that lets anybody in. */
import { describe, expect, it } from 'vitest'
import type { Recording } from '../src/api'
import { toShow } from '../src/keep'
import { heldOf, toChange } from '../src/part'
import { toFix } from '../src/wrong'

const PART = heldOf({ tag: 'h2', attributes: {}, html: '<h2>Desk lamp</h2>', text: 'Desk lamp' }, 0, 0)
const FILM = { id: 'rec-1', ms: 12_000, width: 780, height: 1688, started: 1, title: 'Desk lamp', format: 'mp4' }

describe.each<[string, (url: string) => string]>([
  ['what went wrong', (url) => toFix(url, 's1', [], 0)],
  ['a part that is held', (url) => toChange(url, 's1', PART, 'Make it bigger')],
  ['a recording', (url) => toShow({ ...FILM, url } as Recording, [])],
])('%s', (_, told) => {
  /** The address in it, up to the space or the bracket after it. */
  const address = (url: string) => /(?:https?|file|data):[^\s)]*/.exec(told(url))?.[0]
  const RESET = 'https://shop.acme.example/reset'

  it.each([
    ['a query', `${RESET}?token=s3cret`, RESET],
    ['a fragment', `${RESET}#access_token=s3cret`, RESET],
    ['both', `${RESET}?state=s3cret#code=s3cret`, RESET],
    ['a fragment with a query in it', `${RESET}#/in?code=s3cret`, RESET],
    ['a name and a password', 'https://ana:s3cret@shop.acme.example/reset', RESET],
    ['none of them', RESET, RESET],
    ['an @ in its path', 'https://shop.acme.example/@ana', 'https://shop.acme.example/@ana'],
  ])('names the page without %s', (_, url, said) => {
    expect(address(url)).toBe(said)
    expect(told(url)).not.toContain('s3cret')
  })

  it('has the first characters of a page that is its own address', () => {
    const url = `data:text/html,<a%20href="?a#b">${'x'.repeat(40_000)}`
    expect(address(url)).toBe(`${url.slice(0, 1000)}…`)
  })
})
