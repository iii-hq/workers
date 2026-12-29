import { renderToStaticMarkup } from 'react-dom/server'
import { expect, test } from 'vitest'
import { HarnessMark } from './HarnessMark'

const svg = '<svg viewBox="0 0 16 16"><path d="M0 0h16v16H0z"/></svg>'

function markup(harness: {
  id: string
  name: string
  mark?: string
  icon_svg?: string
}) {
  return renderToStaticMarkup(<HarnessMark harness={harness} />)
}

test('Codex is OpenAI’s knot, black in light and white in dark', () => {
  for (const id of ['codex', 'acp-codex']) {
    const html = markup({ id, name: 'Codex' })
    expect(html).toContain('data-logo="openai"')
    expect(html).toContain('--logo-light:#000000;--logo-dark:#ffffff')
  }
})

test('an agent installed from the ACP registry has the logo of its id there', () => {
  const goose = markup({ id: 'acp-reg-goose', name: 'goose' })
  expect(goose).toContain('data-logo=')
  expect(goose).toEqual(markup({ id: 'goose', name: 'goose' }))
})

test('the catalogue’s mark names the logo of a harness the console has no entry for', () => {
  expect(
    markup({
      id: 'claude-tmux',
      name: 'Claude Code (tmux)',
      mark: 'claude-code',
    }),
  ).toEqual(markup({ id: 'acp-claude', name: 'Claude Code' }))
  expect(markup({ id: 'acp-claude', name: 'X', mark: 'gemini' })).toEqual(
    markup({ id: 'acp-gemini', name: 'X' }),
  )
})

test('the mark may be an agent only the ACP registry has', () => {
  expect(
    markup({ id: 'poolside-tmux', name: 'Poolside', mark: 'acp-poolside' }),
  ).toContain('data-logo="poolside"')
})

test('a mark nobody knows falls back to the id, before the harness’s own logo', () => {
  expect(
    markup({ id: 'acp-claude', name: 'X', mark: 'nobody', icon_svg: svg }),
  ).toEqual(markup({ id: 'acp-claude', name: 'X' }))
})

test('an agent the console doesn’t know shows the logo it brings', () => {
  for (const mark of [undefined, 'nobody'])
    expect(
      markup({ id: 'acp-mine', name: 'Mine', mark, icon_svg: svg }),
    ).toContain('data-logo="own"')
})

test('an agent added under its registry id has the registry’s logo, unless it brings one', () => {
  expect(markup({ id: 'acp-poolside', name: 'Poolside' })).toContain(
    'data-logo="poolside"',
  )
  expect(
    markup({ id: 'acp-nova', name: 'Somebody’s Nova', icon_svg: svg }),
  ).toContain('data-logo="own"')
})

test('without any logo, the initial', () => {
  expect(markup({ id: 'acp-mine', name: 'Mine' })).toMatch(
    /data-logo="initial"[^>]*>M</,
  )
  // An id that is also a property of every object is no logo.
  expect(markup({ id: 'constructor', name: 'C' })).toContain(
    'data-logo="initial"',
  )
})

test('iii keeps its own mark', () => {
  expect(markup({ id: 'iii', name: 'iii', mark: 'claude-code' })).toContain(
    'data-logo="iii"',
  )
})
