import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { LiveBadge, LiveFeedProvider, liveFeedState } from './LiveBadge'

describe('liveFeedState', () => {
  it('reads live, paused, and offline over either', () => {
    expect(liveFeedState(false, true)).toBe('live')
    expect(liveFeedState(true, true)).toBe('paused')
    expect(liveFeedState(false, false)).toBe('offline')
    expect(liveFeedState(true, false)).toBe('offline')
  })
})

describe('LiveBadge', () => {
  it('is a plain status label outside a feed provider', () => {
    const html = renderToStaticMarkup(<LiveBadge live={false} />)
    expect(html).toContain('role="status"')
    expect(html).toContain('Complete')
    expect(html).not.toContain('<button')
  })

  it('becomes the pause control inside a feed provider', () => {
    const render = (state: 'live' | 'paused' | 'offline') =>
      renderToStaticMarkup(
        <LiveFeedProvider value={{ state, onToggle: () => {} }}>
          <LiveBadge live restLabel="Paused" />
        </LiveFeedProvider>,
      )
    const live = render('live')
    expect(live).toContain('<button')
    expect(live).toContain('aria-label="Pause live updates"')
    expect(live).toContain('aria-pressed="false"')
    expect(live).toContain('>Live<')

    const paused = render('paused')
    expect(paused).toContain('aria-label="Pause live updates"')
    expect(paused).toContain('aria-pressed="true"')
    expect(paused).toContain('>Paused<')

    const offline = render('offline')
    expect(offline).toContain('data-live-feed="offline"')
    expect(offline).toContain('>Offline<')
  })
})
