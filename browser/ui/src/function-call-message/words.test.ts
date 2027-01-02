import type { FunctionCallMessage } from '@iii-dev/console-ui'
import { describe, expect, it } from 'vitest'
import { browserRowSummary } from './words'

const ok = (details: unknown) => ({ content: [], details })
const said = (message: string) => ({ error: { kind: 'function_error', message } })
const running = { running: true, output: undefined }
const waiting = { pendingApproval: true, output: undefined }
const declined = { output: { error: { details: { status: 'denied', denied_by: 'user' } } } }

function words(op: string, input: unknown, output: unknown = {}, extra: Partial<FunctionCallMessage> = {}) {
  return browserRowSummary({
    id: 'm',
    role: 'function-call',
    functionId: `browser::${op}`,
    input,
    output: ok(output),
    createdAt: 0,
    ...extra,
  })
}

const url = 'https://example.com/docs'
const secret = `${url}?key=SECRET`
const page = { url, title: 'Docs' }
const link = { text: 'example.com/docs', to: { url } }

describe('opening a page', () => {
  it('names it without its query, in the tense of the call, and links it once it is there', () => {
    expect(words('navigate', { url: secret }, { ok: true, url: secret, timed_out: false })).toEqual({
      title: 'Opened example.com/docs',
    })
    expect(words('navigate', { url }, { ok: true, url, timed_out: false })).toEqual({
      title: 'Opened example.com/docs',
      link,
    })
    const token = `${url}#access_token=SECRET`
    expect(words('navigate', { url: token }, { ok: true, url: token, timed_out: false })).toEqual({
      title: 'Opened example.com/docs',
      link,
    })
    expect(words('navigate', { url }, undefined, running)).toEqual({ title: 'Opening example.com/docs' })
    expect(words('navigate', { url }, undefined, waiting)).toEqual({ title: 'Open example.com/docs' })
    expect(words('navigate', { url }, undefined, declined)).toEqual({ title: 'Declined to open example.com/docs' })
    expect(
      words('navigate', { url: secret }, undefined, { output: said(`origin '${secret}' is denied\nmore`) }),
    ).toEqual({ title: 'Failed to open example.com/docs', subtitle: "origin 'example.com/docs' is denied" })
  })

  it.each([
    [
      'an error page',
      { ok: false, url, timed_out: false, error: 'net::ERR_NAME_NOT_RESOLVED' },
      { title: 'Failed to open example.com/docs', subtitle: 'net::ERR_NAME_NOT_RESOLVED', failed: true },
    ],
    [
      'a redirect',
      { ok: true, url: 'https://example.com/login', timed_out: false },
      { title: 'Opened example.com/login', link: { text: 'example.com/login', to: { url: 'https://example.com/login' } } },
    ],
    [
      'a slow page, while the tab still names the one before',
      { ok: true, url: 'https://old.dev/', timed_out: true },
      { title: 'Opened example.com/docs', subtitle: 'It did not finish loading in time', link },
    ],
    [
      'a file',
      { ok: true, url: 'about:blank', timed_out: false, download: { guid: 'g', file_name: 'a.pdf' } },
      { title: 'Started downloading a.pdf' },
    ],
    [
      'a refused file',
      { ok: true, url: 'about:blank', timed_out: false, download: { guid: 'g', file_name: 'a.pdf', refused: true } },
      { title: 'Failed to download a.pdf', subtitle: 'Downloads from this site are not allowed', failed: true },
    ],
  ])('%s', (_, output, summary) => {
    expect(words('navigate', { url }, output)).toEqual(summary)
  })

  it.each([
    ['http://localhost:3000/a?t=1', 'Opened localhost:3000/a'],
    ['https://me:SECRET@example.com/a', 'Opened example.com/a'],
    ['file:///tmp/report.html', 'Opened report.html'],
    ['about:blank', 'Opened an empty page'],
  ])('%s is no link', (address, title) => {
    expect(words('navigate', { url: address }, { ok: true, url: address })).toEqual({ title })
  })

  it('shows nothing of an address that is still being written', () => {
    for (const half of ['https://me:SECRET', 'https://me:SEC.RET@', 'ht', undefined])
      expect(JSON.stringify(words('navigate', { url: half }, undefined, running))).not.toMatch(/SEC/)
    expect(words('navigate', undefined)).toBeNull()
  })

  it('a tab whose page did not load is open, but failed', () => {
    const started = { session_id: 's', url: 'chrome-error://chromewebdata/', error: 'net::ERR_FAILED' }
    expect(words('sessions::start', { url, incognito: true }, started)).toEqual({
      title: 'Opened a new private tab',
      subtitle: 'example.com/docs did not load: net::ERR_FAILED',
      failed: true,
    })
    expect(words('sessions::start', { url }, { session_id: 's', url })).toEqual({
      title: 'Opened example.com/docs in a new tab',
      link,
    })
    expect(words('sessions::start', {}, { session_id: 's', url: 'about:blank' })).toEqual({ title: 'Opened an empty tab' })
  })
})

describe('acting on a page', () => {
  const act = (input: object, extra = {}) => words('act', { session_id: 's', ...input }, { ok: true, detail: 'x' }, extra)

  it.each([
    [{ action: 'click', ref: 'e3' }, 'Clicked on the page'],
    [{ action: 'click', button: 'right' }, 'Right-clicked on the page'],
    [{ action: 'click', click_count: 2 }, 'Double-clicked on the page'],
    [{ action: 'type', text: 'SECRET' }, 'Typed into the page'],
    [{ action: 'select', option: 'SECRET' }, 'Chose an option on the page'],
    [{ action: 'press', key: 'Enter' }, 'Pressed Enter'],
    [{ action: 'press', key: 'SECRET' }, 'Pressed a key'],
    [{ action: 'scroll', delta_y: -200 }, 'Scrolled up the page'],
    [{ action: 'scroll' }, 'Scrolled down the page'],
    [{ action: 'scroll', delta_x: 80 }, 'Scrolled the page sideways'],
  ])('%o', (input, title) => {
    expect(act(input)).toEqual({ title })
  })

  it.each([
    [
      'click on e3 refused: the element is covered by div#consent. Re-read the page (browser::elements) and act.',
      'the element is covered by div#consent',
    ],
    ['select on e3 refused: no enabled option matches "SECRET"; options: A, B. Re-read the page', 'The list has no such option'],
    ["unsupported key 'SECRET'", 'The browser knows no such key'],
  ])('a refusal is short and repeats no value: %s', (message, subtitle) => {
    expect(act({ action: 'click' }, { output: said(message) })).toEqual({ title: 'Failed to click on the page', subtitle })
  })

  it('has no words for an action nobody knows', () => {
    expect(act({ action: 'dance' })).toBeNull()
    expect(words('act', undefined)).toBeNull()
  })
})

describe('browser::run', () => {
  const goal = 'Log in with the password SECRET'
  const step = (error?: string) => ({ operation: 'CLICK', page_changed: true, ...(error ? { error } : {}) })

  it('counts the steps, and never shows the goal', () => {
    expect(words('run', { goal }, { status: 'done', steps: [step(), step()], page })).toEqual({
      title: 'Took 2 steps on example.com/docs',
      link,
    })
    expect(words('run', { goal }, undefined, waiting)).toEqual({ title: 'Click and type on the page' })
  })

  it('a refused step does not fail a run that got there', () => {
    expect(words('run', { goal }, { status: 'done', steps: [step('covered'), step()], page })).toEqual({
      title: 'Took 2 steps on example.com/docs',
      subtitle: '1 of 2 steps failed on the way',
      link,
    })
  })

  it.each([
    ['blocked', {}, 'It found no way to go on'],
    ['needs_text', { needs_text: { ref: 'n1', label: 'Title' } }, 'It needs a text for “Title”'],
    ['max_steps', {}, 'It ran out of steps before it was done'],
  ])('a run that ended as %s failed', (status, more, subtitle) => {
    expect(words('run', { goal }, { status, steps: [step()], page, ...more })).toEqual({
      title: 'Took 1 step on example.com/docs',
      subtitle,
      failed: true,
    })
  })

  it('a run that did nothing at all failed to', () => {
    expect(words('run', { goal }, { status: 'judge_unavailable', reason: 'x', steps: [], page })).toEqual({
      title: 'Failed to click and type on example.com/docs',
      subtitle: 'No judge was there to choose the steps',
      failed: true,
    })
  })
})

describe('the rest of the browser', () => {
  it.each([
    ['snapshot', {}, page, { title: 'Read example.com/docs', link }],
    [
      'screenshot',
      {},
      // The harness wraps the envelope a screenshot already is.
      { content: [{ type: 'image', data: 'A' }, { type: 'text', text: 'Page' }], details: { session_id: 's', url } },
      { title: 'Took a screenshot of example.com/docs', link },
    ],
    [
      'evaluate',
      { expression: 'x' },
      { ok: false, error: 'ReferenceError: x' },
      { title: 'Failed to run a script in the page', subtitle: 'The script failed with a ReferenceError', failed: true },
    ],
    ['history', { action: 'back' }, { ok: true, url, moved: false }, { title: 'Found no page to go back to' }],
    ['history', { action: 'back' }, { ok: true, url, moved: true }, { title: 'Went back to example.com/docs', link }],
    [
      'handoff',
      { instructions: 'Solve the puzzle' },
      { confirmed: false, via: 'timeout' },
      {
        title: 'Nobody confirmed in the browser: Solve the puzzle',
        subtitle: 'The time to answer ran out',
        failed: true,
      },
    ],
    ['sessions::list', {}, { sessions: [{}] }, { title: 'Listed 1 open tab' }],
    ['sessions::stop', {}, { ok: true, was_running: false }, { title: 'Found no tab to stop using', subtitle: 'It was already closed' }],
    ['downloads::list', {}, { downloads: [] }, { title: 'Found no downloads' }],
    ['download', { guid: 'g' }, { ok: true, file_name: 'a.pdf' }, { title: 'Read the download a.pdf' }],
    ['upload', { files: [{ name: 'a.pdf' }] }, { ok: true }, { title: 'Attached a.pdf to a form on the page' }],
    ['find-in-page', { query: 'price' }, { ok: true, count: 0 }, { title: 'Found no “price” in the page' }],
    ['cookies::set', { cookies: [{ name: 'SECRET', value: 'SECRET', domain: '.x.dev' }] }, { ok: true }, { title: 'Set 1 cookie for x.dev' }],
    [
      'clear-data',
      {},
      { ok: true, cleared: ['cookies', 'cache'] },
      {
        title: 'Deleted the cookies of this site and the browser’s cache',
        subtitle: 'Not deleted: storage',
        failed: true,
      },
    ],
    ['recording::stop', {}, { ok: false, frames: 0 }, { title: 'Found no recording to stop', subtitle: 'None was running' }],
    [
      'recording::stop',
      {},
      { ok: true, path: '/tmp/a.webm', frames: 9 },
      { title: 'Saved the recording a.webm', link: { text: 'a.webm', to: { file: '/tmp/a.webm' } } },
    ],
    ['chromium::install', {}, { status: 'already-installed' }, { title: 'Chromium was already there' }],
    // Not in the scraping renderer's own list, so the general one words it.
    ['auto-fetch', { url }, { status: 200, url }, { title: 'Fetched example.com/docs', link }],
  ])('%s %o', (op, input, output, summary) => {
    expect(words(op, input, output)).toEqual(summary)
  })

  it('an approval names all that is lost', () => {
    expect(words('clear-data', {}, undefined, waiting)?.title).toBe(
      'Delete the cookies and storage of this site and the browser’s cache',
    )
    expect(words('clear-browser-data', {}, undefined, waiting)?.title).toBe(
      'Delete all browser data: every site’s logins, and the downloads',
    )
  })

  it('claims no count while the answer is not loaded', () => {
    expect(words('cookies::list', {}, null)).toEqual({ title: 'Listed cookies' })
  })

  it('leaves the plumbing to the description', () => {
    for (const op of ['frame', 'pick::start', 'stream::renew']) expect(words(op, {})).toBeNull()
  })
})

describe('scraping', () => {
  const urls = ['https://a.dev', 'https://b.dev']

  it.each([
    ['fetch', { url }, { status: 200 }, { title: 'Fetched example.com/docs', link }],
    ['fetch', { url }, { status: 404 }, { title: 'Fetched example.com/docs', subtitle: 'HTTP 404', failed: true }],
    ['fetch', { url, method: 'post' }, { status: 200 }, { title: 'Sent a POST to example.com/docs' }],
    [
      'dynamic-fetch',
      { urls },
      { results: [{ status: 200 }, { url: 'https://b.dev', error: 'boom' }] },
      { title: 'Fetched 2 pages', subtitle: '1 of 2 failed', failed: true },
    ],
    [
      'fetch',
      { urls: ['https://b.dev'] },
      { results: [{ url: 'https://b.dev', error: 'boom at https://b.dev/?k=SECRET' }] },
      { title: 'Failed to fetch b.dev', subtitle: 'boom at b.dev', failed: true },
    ],
    [
      'crawl',
      { url },
      { stats: { crawled: 12, items: 12, errors: 0 }, items: [{ status: 200 }] },
      { title: 'Crawled 12 pages from example.com/docs', link },
    ],
    [
      'crawl',
      { url },
      { stats: { crawled: 12, items: 9, errors: 3 }, items: [{ error: 'x' }, { status: 200 }] },
      { title: 'Crawled 12 pages from example.com/docs', subtitle: '3 of 12 pages failed', failed: true },
    ],
    [
      'crawl',
      { url },
      { stats: { crawled: 1, items: 0, errors: 1 }, items: [{ error: '404 not found' }] },
      { title: 'Failed to crawl example.com/docs', subtitle: '404 not found', failed: true },
    ],
    [
      'crawl',
      { url },
      { stats: { crawled: 12, items: 0, errors: 12 }, items: [{ error: 'x' }] },
      { title: 'Failed to crawl example.com/docs', subtitle: '12 of 12 pages failed', failed: true },
    ],
    [
      'crawl',
      { url },
      { stats: { crawled: 0, items: 0, errors: 0 }, items: [], robots_skipped: [url] },
      { title: 'Failed to crawl example.com/docs', subtitle: 'The site’s robots.txt does not allow it', failed: true },
    ],
    ['css', { html: '<p>', query: '.price' }, { result: ['1'] }, { title: 'Searched a page’s HTML for “.price”' }],
    ['css', { html: '<p>', query: '.price' }, { result: null }, { title: 'Found nothing for “.price” in a page’s HTML' }],
    ['find-by-text', { text: 'Buy' }, { count: 0, items: [] }, { title: 'Found nothing for “Buy” in a page’s HTML' }],
    ['session-close', {}, { closed: false }, { title: 'Found no session to close', subtitle: 'It was already closed' }],
  ])('%s %o', (op, input, output, summary) => {
    expect(words(op, input, output)).toEqual(summary)
  })

  it('has no words without an address', () => {
    for (const op of ['fetch', 'crawl', 'map', 'screenshot-url']) expect(words(op, undefined)).toBeNull()
  })
})

describe('what must not reach a row', () => {
  const failed = (message: string) => ({ output: { error: { kind: 'function_error', message, content: [] } } })
  const line = (name: string, input: unknown, message: string) => words(name, input, undefined, failed(message))?.subtitle

  it.each([
    ['transport error fetching https://x.dev/a_(b)?token=SECRET: timed out', 'transport error fetching x.dev/a_(b): timed out'],
    ['could not load (https://me:p)SECRET@x.dev/a).', 'could not load (x.dev/a).'],
  ])('an address in a reason: %s', (message, shown) => {
    expect(line('fetch', { url: 'https://x.dev' }, message)).toBe(shown)
  })

  it('a value the parser quotes', () => {
    const message = 'invalid type: integer `4821`, expected a string'
    expect(line('act', { action: 'type', text: 4821 }, message)).toBe('The call had a value of the wrong kind')
  })

  it('what a script says in its error', () => {
    const say = (error: string) => words('execute', { code: 'x' }, { ok: false, error })?.subtitle
    expect(say('Error: session=SECRET')).toBe('The script failed')
    expect(say('waitFor timed out after 10000ms: #SECRET')).toBe('It took too long')
  })

  it('a sign-in whose address is still being written', () => {
    const running = { running: true, output: undefined }
    expect(words('navigate', { url: 'https://ghp_SECRET' }, undefined, running)?.title ?? '').not.toContain('SECRET')
  })
})

it.each([
  'http://nas.local/',
  'http://router/',
  'http://db.internal/a',
  'http://localhost./',
  'http://100.101.102.103/',
  'http://[fd00::1]/',
  'https://example.com/verify?token=x',
])('%s is not linked', (address) => {
  expect(words('navigate', { url: address }, { ok: true, url: address })).not.toHaveProperty('link')
})

it('a session that may run on Chromium does not claim to have posted', () => {
  const input = { session_id: 's', url: 'https://example.com/form', method: 'post' }
  expect(words('session-fetch', input, { status: 200 })).toEqual({ title: 'Requested example.com/form' })
  expect(words('session-fetch', input, undefined, { pendingApproval: true, output: undefined })?.title).toBe(
    'Send a POST to example.com/form',
  )
  expect(words('dynamic-fetch', input, { status: 200 })?.title).toBe('Fetched example.com/form')
})

it('an empty text that replaced nothing emptied nothing', () => {
  const act = (detail: string) => words('act', { action: 'type', text: '' }, { ok: true, detail })?.title
  expect(act('inserted 0 characters')).toBe('Typed nothing into the page')
  expect(act('replaced the value with 0 characters')).toBe('Emptied a field on the page')
})
