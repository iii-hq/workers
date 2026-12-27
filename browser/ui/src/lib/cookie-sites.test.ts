import { describe, expect, it } from 'vitest'
import { parseCookieFile } from './browser'
import { cookieSites, cookiesOf, findSites, loadedSentence, otherHosts } from './cookie-sites'

const NOW = Date.UTC(2026, 0, 1)
const LATER = NOW / 1000 + 3600
const cookie = (domain: string | undefined, name = 'c', expires?: number) => ({
  name,
  value: 'made-up',
  ...(domain === undefined ? {} : { domain }),
  ...(expires === undefined ? {} : { expires }),
})
const names = (list: { site: string; cookies: unknown[] }[]) =>
  list.map((s) => [s.site, s.cookies.length])

describe('the sites of a cookie file', () => {
  it('puts a host under the domain the file has a shared cookie for', () => {
    const { sites } = cookieSites(
      [
        cookie('accounts.example.com'),
        cookie('.example.com'),
        cookie('.mail.example.com'),
        cookie('Example.com'),
        cookie('other.test'),
      ],
      NOW,
    )
    expect(names(sites)).toEqual([
      ['example.com', 4],
      ['other.test', 1],
    ])
  })

  it('keeps hosts apart that share no cookie', () => {
    const { sites } = cookieSites(
      [cookie('one.pages.test'), cookie('two.pages.test'), cookie('pages.test'), cookie('notexample.com'), cookie('.example.com')],
      NOW,
    )
    expect(names(sites)).toEqual([
      ['example.com', 1],
      ['notexample.com', 1],
      ['one.pages.test', 1],
      ['pages.test', 1],
      ['two.pages.test', 1],
    ])
  })

  it('leaves out what has expired and counts it', () => {
    const { sites, expired } = cookieSites(
      [cookie('a.test', 'old', NOW / 1000 - 1), cookie('a.test', 'new', LATER), cookie('a.test', 'session')],
      NOW,
    )
    expect(sites[0].cookies.map((c) => c.name)).toEqual(['new', 'session'])
    expect(expired).toBe(1)
  })

  it('has a row for cookies that name no site', () => {
    expect(names(cookieSites([cookie(undefined)], NOW).sites)).toEqual([['', 1]])
  })

  it('finds a site by any of its hosts', () => {
    const { sites } = cookieSites([cookie('.example.com'), cookie('login.example.com'), cookie('b.test')], NOW)
    expect(names(findSites(sites, ' LOGIN '))).toEqual([['example.com', 2]])
    expect(findSites(sites, '')).toHaveLength(2)
    expect(findSites(sites, 'nothing')).toEqual([])
  })

  it('gives the cookies of the picked sites only, as they are in the file', () => {
    const file = [
      '# Netscape HTTP Cookie File',
      `#HttpOnly_.example.com\tTRUE\t/\tTRUE\t${LATER}\tsid\tone`,
      `b.test\tFALSE\t/app\tFALSE\t0\tpref\ttwo`,
    ].join('\n')
    const { sites } = cookieSites(parseCookieFile(file), NOW)
    expect(cookiesOf(sites, new Set())).toEqual([])
    expect(cookiesOf(sites, new Set(['example.com']))).toEqual([
      { name: 'sid', value: 'one', domain: '.example.com', path: '/', host_only: false, secure: true, http_only: true, expires: LATER },
    ])
  })

  it('knows a cookie of one host alone', () => {
    const file = [`a.test\tFALSE\t/\tTRUE\t0\tone\tx`, `.a.test\tTRUE\t/\tTRUE\t0\ttwo\tx`].join('\n')
    expect(parseCookieFile(file).map((c) => c.host_only)).toEqual([true, false])
    const json = [
      { name: 'one', value: 'x', domain: 'a.test' },
      { name: 'two', value: 'x', domain: '.a.test' },
      { name: 'three', value: 'x', domain: 'a.test', hostOnly: false },
    ]
    expect(parseCookieFile(JSON.stringify(json)).map((c) => c.host_only)).toEqual([true, false, false])
  })

  it('takes a value that is empty, a flag it doesn’t know, and milliseconds', () => {
    const file = [`a.test\t0\t/\tTRUE\t0\tempty\t`, `.b.test\tTRUE\t/\tTRUE\t${LATER * 1000}\tms\tx`].join('\n')
    expect(parseCookieFile(`${file}\n`)).toMatchObject([
      { name: 'empty', value: '', host_only: true },
      { name: 'ms', host_only: false, expires: LATER },
    ])
    const old = JSON.stringify([{ name: 'c', value: 'x', domain: 'a.test', expirationDate: NOW - 1000 }])
    expect(cookieSites(parseCookieFile(old), NOW)).toEqual({ sites: [], expired: 1 })
  })

  it('reads an odd flag as the narrow one, and a line with spaces around it', () => {
    const json = [true, 'true', 1, 'false'].map((hostOnly) => ({ name: 'c', value: 'x', domain: '.a.test', hostOnly }))
    for (const c of parseCookieFile(JSON.stringify(json)))
      expect(c).toMatchObject({ domain: 'a.test', host_only: true })
    expect(parseCookieFile(`  .a.test\tTRUE\t/\tTRUE\t0\tc\tx `)).toMatchObject([
      { domain: '.a.test', host_only: false, value: 'x' },
    ])
    // An older worker goes by the dot alone.
    expect(parseCookieFile(`.a.test\tFALSE\t/\tTRUE\t0\tc\tx`)[0].domain).toBe('a.test')
  })

  it('groups under no address or bare name, and names the hosts of a row', () => {
    const list = ['.localhost', 'app.localhost', '.0.0.1', '127.0.0.1', '.co.test', 'a.co.test', 'b.co.test', 'c.co.test', 'd.co.test']
    const { sites } = cookieSites(list.map((d) => cookie(d)), NOW)
    expect(names(sites)).toEqual([
      ['0.0.1', 1],
      ['127.0.0.1', 1],
      ['app.localhost', 1],
      ['co.test', 5],
      ['localhost', 1],
    ])
    expect(otherHosts(sites[3])).toBe('a.co.test, b.co.test, c.co.test and 1 more')
    expect(otherHosts(sites[1])).toBe('')
  })

  it('says what arrived, and never a name or a value', () => {
    const some = [cookie('.a.test', 'sid'), cookie('b.test', 'sid'), cookie('b.test', 'x')]
    expect(loadedSentence(1, some.slice(0, 1), [])).toBe('Loaded 1 cookie.')
    const said = loadedSentence(0, some, [0, 1, 2])
    expect(said).toBe('Loaded 0 cookies. The browser refused 3: a.test (1), b.test (2).')
    expect(said).not.toMatch(/sid|made-up/)
  })
})
