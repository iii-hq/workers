import type { PanelContextEvent } from '@iii-dev/console-ui'
import { describe, expect, it, vi } from 'vitest'
import { type RouteExitNode, readExitNodes, routeFocusOf, withFirst } from './egress'

const node = (name: string, listed_as: string | null = null): RouteExitNode => ({
  name,
  dns_name: `${name}.example.ts.net`,
  addresses: ['100.64.0.1'],
  online: true,
  in_use: false,
  listed_as,
})

describe('choosing the first exit node', () => {
  it('moves one the route lists to the front, under the name it has there', () => {
    expect(withFirst(['home', '100.64.0.9', 'hub'], node('nine', '100.64.0.9'))).toEqual(['100.64.0.9', 'home', 'hub'])
  })

  it('adds a new one by the name only it has', () => {
    expect(withFirst(['home', 'hub'], node('office'))).toEqual(['office.example.ts.net', 'home', 'hub'])
  })
})

describe('asking a route for its exit nodes', () => {
  it('turns a failed call into the reason there are none', async () => {
    const call = vi.fn(async () => {
      throw new Error('timed out')
    })
    expect(await readExitNodes({ call }, 'home')).toEqual({ nodes: [], reason: 'timed out' })
  })
})

describe('opening the page at a route', () => {
  const event = (context: PanelContextEvent['context']): PanelContextEvent => ({ id: 7, pageId: 'tailscale', context })

  it('takes the route another page names', () => {
    expect(routeFocusOf(event({ section: 'egress-routes', route: 'home' }))).toEqual({ id: 7, route: 'home' })
    expect(routeFocusOf(event({ section: 'egress-routes' }))).toEqual({ id: 7, route: null })
  })

  it('ignores every other context', () => {
    const others: PanelContextEvent['context'][] = [{}, { section: 'share' }, null, 'egress-routes', ['egress-routes']]
    for (const context of others) {
      expect(routeFocusOf(event(context))).toBeNull()
    }
    expect(routeFocusOf(undefined)).toBeNull()
  })
})
