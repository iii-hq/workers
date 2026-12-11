import assert from 'node:assert/strict'
import test from 'node:test'
import { AGENT_SYMBOL_MARKS, AGENT_SYMBOL_OPTIONS, AGENT_SYMBOL_PATHS, AgentSymbol, agentSymbolKey } from './agent-symbol.mjs'

/** The harness `SubagentIcon` tokens, as iii-directory validates them. */
const HARNESS_TOKENS = ['agent', 'code', 'search', 'terminal', 'database', 'test', 'review', 'docs', 'design']

test('every harness icon token has a mark, and the picker offers each once with a label', () => {
  for (const token of HARNESS_TOKENS) {
    assert.ok(Array.isArray(AGENT_SYMBOL_PATHS[token]) && AGENT_SYMBOL_PATHS[token].length > 0, token)
  }
  assert.deepEqual(
    AGENT_SYMBOL_OPTIONS.map((o) => o.token),
    HARNESS_TOKENS,
  )
  for (const option of AGENT_SYMBOL_OPTIONS) assert.match(option.label, /^[A-Z][a-z]+$/)
})

test('marks stay on their grid: every coordinate stays inside the frame', () => {
  for (const [key, mark] of Object.entries(AGENT_SYMBOL_MARKS)) {
    const edge = mark.viewBox ? Number(mark.viewBox.split(' ')[2]) : 24
    for (const { d } of mark.paths) {
      const numbers = d.match(/-?\d*\.?\d+(?:e-?\d+)?/g).map(Number)
      for (const n of numbers) assert.ok(n >= -edge && n <= edge, `${key}: ${n} in ${d}`)
    }
  }
})

test('the key falls back: unknown or missing tokens show the spark, the bundled profiles their own mark', () => {
  assert.equal(agentSymbolKey('code'), 'code')
  assert.equal(agentSymbolKey('rocket'), 'agent')
  assert.equal(agentSymbolKey(null), 'agent')
  assert.equal(agentSymbolKey(undefined, 'deepwork'), 'deepwork')
  assert.equal(agentSymbolKey('agent', 'workflow'), 'workflow')
  assert.equal(agentSymbolKey('search', 'workflow'), 'search')
})

test('renders a Lucide-shaped svg: sized, filled in currentColor, decorative unless labelled', () => {
  // `render` is the forwardRef body: props in, the element tree out (no DOM needed).
  const svg = AgentSymbol.render({ icon: 'review', size: 16, className: 'size-4' }, null)
  assert.equal(svg.type, 'svg')
  assert.equal(svg.props.width, 16)
  assert.equal(svg.props.height, 16)
  assert.equal(svg.props.viewBox, '0 0 24 24')
  assert.equal(svg.props.fill, 'currentColor')
  assert.equal(svg.props.stroke, undefined)
  assert.equal(svg.props['data-agent-symbol'], 'review')
  assert.equal(svg.props['aria-hidden'], true)
  assert.equal(svg.props.className, 'size-4')
  // Review is one of the marks Iconly exports in a translated frame.
  assert.equal(svg.props.children.type, 'g')
  assert.equal(svg.props.children.props.transform, AGENT_SYMBOL_MARKS.review.transform)
  const paths = svg.props.children.props.children
  assert.equal(paths.length, AGENT_SYMBOL_PATHS.review.length)
  assert.ok(paths.every((child) => child.type === 'path' && typeof child.props.d === 'string'))

  const labelled = AgentSymbol.render({ icon: 'code', 'aria-label': 'Code' }, null)
  assert.equal(labelled.props['aria-label'], 'Code')
  assert.equal(labelled.props['aria-hidden'], undefined)
})
