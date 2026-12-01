// @vitest-environment jsdom
import { act } from 'react'
import { describe, expect, it } from 'vitest'
import { renderApp } from './render-helpers'

describe('HostView', () => {
  it('draws the root card of a bundle', async () => {
    const r = await renderApp(`
      import { Column, defineApp, Text } from '@iii-dev/native-ui'
      defineApp({ pages: { root: () => <Column><Text testTag="hello">Hello</Text></Column> } })
    `)
    expect(r.container.querySelector('.nui-card-page')).not.toBeNull()
    expect(r.host.getState().status).toBe('running')
    act(() => {})
    r.unmount()
  })
})
