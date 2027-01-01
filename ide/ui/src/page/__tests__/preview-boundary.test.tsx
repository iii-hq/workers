import { describe, expect, it } from 'vitest'
import { PreviewBoundary } from '../PreviewBoundary'

type Props = PreviewBoundary['props']

/** One boundary, as React drives it. */
function boundary(contents: string) {
  const props = (next: string): Props => ({ contents: next, fallback: 'failed', children: 'table' })
  const it = new PreviewBoundary(props(contents))
  const render = (next: string) => {
    const change = PreviewBoundary.getDerivedStateFromProps(props(next), it.state)
    it.state = { ...it.state, ...change }
    return it.render()
  }
  const fail = () => {
    it.state = { ...it.state, ...PreviewBoundary.getDerivedStateFromError() }
  }
  return { render, fail }
}

describe('PreviewBoundary', () => {
  it('stays failed for the same text, and tries again for another', () => {
    const { render, fail } = boundary('bad')
    expect(render('bad')).toBe('table')
    fail()
    expect(render('bad')).toBe('failed')
    expect(render('good')).toBe('table')
    fail()
    expect(render('good')).toBe('failed')
  })
})
