import { beforeEach, describe, expect, it } from 'vitest'
import { handoffRequested, handoffResolved, resetHandoffs } from '../lib/handoffs'
import {
  bringBrowserOverlayToFront,
  browserOverlaySessions,
  browserPageShows,
  hideBrowserOverlay,
  resetBrowserOverlayStore,
  showBrowserOverlay,
  subscribeBrowserOverlay,
} from './overlay-store'

describe('browser overlay store', () => {
  beforeEach(() => {
    resetHandoffs()
    resetBrowserOverlayStore()
  })
  const ask = (session_id: string, handoff_id: string) =>
    handoffRequested({
      session_id,
      handoff_id,
      instructions: 'Sign in',
      confirm_label: 'Continue',
      timestamp: 1,
    })

  it('stacks started sessions with the latest in front and notifies once per change', () => {
    let notified = 0
    const off = subscribeBrowserOverlay(() => {
      notified += 1
    })
    showBrowserOverlay('s1')
    showBrowserOverlay('s1')
    showBrowserOverlay('s2')
    expect(browserOverlaySessions()).toEqual(['s1', 's2'])
    expect(notified).toBe(2)
    off()
  })

  it('brings a picked card to the front and ignores unknown ids', () => {
    showBrowserOverlay('s1')
    showBrowserOverlay('s2')
    showBrowserOverlay('s3')
    bringBrowserOverlayToFront('s1')
    expect(browserOverlaySessions()).toEqual(['s2', 's3', 's1'])
    bringBrowserOverlayToFront('nope')
    expect(browserOverlaySessions()).toEqual(['s2', 's3', 's1'])
  })

  it('hiding removes the card and ignores ids not on the deck', () => {
    showBrowserOverlay('s1')
    showBrowserOverlay('s2')
    hideBrowserOverlay('s2')
    expect(browserOverlaySessions()).toEqual(['s1'])
    let notified = 0
    const off = subscribeBrowserOverlay(() => {
      notified += 1
    })
    hideBrowserOverlay('nope')
    expect(notified).toBe(0)
    off()
  })

  it('no card floats while a browser page is on screen, whatever opened it', () => {
    showBrowserOverlay('s1')
    showBrowserOverlay('s2')
    const close = browserPageShows('s1')
    expect(browserOverlaySessions()).toEqual([])
    showBrowserOverlay('s3')
    expect(browserOverlaySessions()).toEqual([])
    // The page showed s1: only the tabs nobody looked at are left.
    close()
    expect(browserOverlaySessions()).toEqual(['s2', 's3'])
  })

  it('a tab the page shows gets no card, however late its start event arrives', () => {
    const close = browserPageShows('s1')
    showBrowserOverlay('s1')
    close()
    expect(browserOverlaySessions()).toEqual([])
  })

  it('a tab that waits for a person comes to the front, also one without a card', () => {
    showBrowserOverlay('s1')
    showBrowserOverlay('s2')
    ask('s1', 'h1')
    expect(browserOverlaySessions()).toEqual(['s2', 's1'])
    ask('s3', 'h2')
    expect(browserOverlaySessions()).toEqual(['s2', 's1', 's3'])
  })

  it('a tab opened later does not bury one that waits, and a picked card still comes first', () => {
    ask('s1', 'h1')
    showBrowserOverlay('s2')
    showBrowserOverlay('s3')
    expect(browserOverlaySessions()).toEqual(['s2', 's3', 's1'])
    bringBrowserOverlayToFront('s2')
    expect(browserOverlaySessions()).toEqual(['s3', 's1', 's2'])
  })

  it('a request the page leaves unanswered gets its card back, whichever tab it is on', () => {
    showBrowserOverlay('s1')
    ask('s1', 'h1')
    const close = browserPageShows('s1')
    ask('s2', 'h2')
    expect(browserOverlaySessions()).toEqual([])
    close()
    expect(browserOverlaySessions()).toEqual(['s1', 's2'])
  })

  it('a request answered on the page leaves no card behind', () => {
    ask('s1', 'h1')
    const close = browserPageShows('s1')
    handoffResolved({ session_id: 's1', handoff_id: 'h1', via: 'confirm_call', timestamp: 2 })
    close()
    expect(browserOverlaySessions()).toEqual([])
  })

  it('a card that came up only for a request goes with it; an older one stays', () => {
    const end = (session_id: string, handoff_id: string) =>
      handoffResolved({ session_id, handoff_id, via: 'timeout', timestamp: 2 })
    showBrowserOverlay('s1')
    ask('s1', 'h1')
    ask('s2', 'h2')
    expect(browserOverlaySessions()).toEqual(['s1', 's2'])
    end('s1', 'h1')
    end('s2', 'h2')
    expect(browserOverlaySessions()).toEqual(['s1'])
  })

  it('a request that ends behind a page leaves no card, also when the page changed tabs', () => {
    const first = browserPageShows('s1')
    ask('s2', 'h1')
    first()
    const second = browserPageShows('s3')
    handoffResolved({ session_id: 's2', handoff_id: 'h1', via: 'timeout', timestamp: 2 })
    second()
    expect(browserOverlaySessions()).toEqual([])
  })

  it('a card the person hid stays away until something new is asked', () => {
    ask('s1', 'h1')
    hideBrowserOverlay('s1')
    ask('s2', 'h2')
    expect(browserOverlaySessions()).toEqual(['s2'])
    ask('s1', 'h3')
    expect(browserOverlaySessions()).toEqual(['s2', 's1'])
  })

  it('cards stay away until the last of several pages is gone', () => {
    showBrowserOverlay('s1')
    const first = browserPageShows(null)
    const second = browserPageShows('s2')
    first()
    first()
    expect(browserOverlaySessions()).toEqual([])
    second()
    expect(browserOverlaySessions()).toEqual(['s1'])
  })
})
