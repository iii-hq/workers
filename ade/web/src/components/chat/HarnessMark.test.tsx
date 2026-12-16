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

test.each([
  'acp-antigravity',
  // No longer a built-in agent, but old conversations still carry the id.
  'acp-claude',
  'acp-codex',
  'acp-grok',
  'acp-opencode',
])('%s shows a brand mark, not an initial', (id) => {
  const html = markup({ id, name: 'X' })
  // The harness's own logo (lib/harness-marks): a colour one is an <img>,
  // a mono one the provider mark; never the initial-letter tile.
  expect(html).toMatch(/data-harness-mark="|data-provider-icon="mark"/)
  expect(html).not.toContain('data-provider-icon="initial"')
})

test('an unknown harness keeps the initial-letter tile', () => {
  expect(markup({ id: 'acp-mine', name: 'Mine' })).toContain(
    'data-provider-icon="initial"',
  )
})

test('the catalogue’s mark draws a harness this console has no entry for, in its brand colour', () => {
  const tmux = markup({
    id: 'claude-tmux',
    name: 'Claude Code (tmux)',
    mark: 'claude-code',
  })
  expect(tmux).toEqual(markup({ id: 'acp-claude', name: 'Claude Code' }))
  // Claude Code's logo is a colour one: drawn as an image, as its maker drew it.
  expect(tmux).toContain('data-harness-mark="logo"')
})

test('the catalogue’s mark wins over this console’s map', () => {
  expect(markup({ id: 'acp-claude', name: 'X', mark: 'gemini' })).toEqual(
    markup({ id: 'acp-gemini', name: 'X' }),
  )
})

test('a mark this console doesn’t ship falls back to its map by id, before the harness’s own icon', () => {
  expect(
    markup({ id: 'acp-claude', name: 'X', mark: 'nobody', icon_svg: svg }),
  ).toEqual(markup({ id: 'acp-claude', name: 'X' }))
})

test('a harness’s own icon draws when no shipped mark stands for it', () => {
  const own = markup({ id: 'acp-mine', name: 'Mine', icon_svg: svg })
  expect(own).toContain('data-provider-icon="mark"')
  expect(own).not.toContain('data-provider-brand')
  const unknownMark = markup({
    id: 'acp-mine',
    name: 'Mine',
    mark: 'nobody',
    icon_svg: svg,
  })
  expect(unknownMark).toContain('data-provider-icon="mark"')
})

test('iii keeps its own mark', () => {
  expect(markup({ id: 'iii', name: 'iii', mark: 'claude-code' })).toContain(
    'data-harness-mark="iii"',
  )
})
