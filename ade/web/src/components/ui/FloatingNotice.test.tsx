import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { FloatingNotice } from './FloatingNotice'

describe('FloatingNotice', () => {
  it('is there to be heard before it has words, and draws nothing then', () => {
    const html = renderToStaticMarkup(<FloatingNotice>{null}</FloatingNotice>)
    expect(html).toContain('role="status"')
    expect(html).not.toMatch(/bg-|shadow|ring-|hidden/)
  })

  it('is heard at once when urgent, and takes clicks only for its actions', () => {
    const urgent = renderToStaticMarkup(
      <FloatingNotice urgent actions={<button type="button">Reload</button>}>
        You are offline
      </FloatingNotice>,
    )
    expect(urgent).toContain('role="alert"')
    expect(urgent).not.toContain('pointer-events-none')
    expect(
      renderToStaticMarkup(<FloatingNotice>Limit reached</FloatingNotice>),
    ).toContain('pointer-events-none')
  })

  it('stays in its pane when it speaks for that alone', () => {
    const inPane = renderToStaticMarkup(
      <FloatingNotice inPane>Loading conversations…</FloatingNotice>,
    )
    expect(inPane).toContain('absolute')
    expect(inPane).not.toContain('fixed')
  })
})
