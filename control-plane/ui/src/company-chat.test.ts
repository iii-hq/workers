import { describe, expect, it } from 'vitest'
import { aboutLabel, activitySectionCopy, messageRefusal, previewButton, previewChips, startLine } from './company'

describe('message refusals', () => {
  it('says the harness is disconnected and that nothing was sent', () => {
    expect(messageRefusal('provider_unavailable', '')).toEqual({ headline: "It didn't take the message", detail: 'Its harness is disconnected. Nothing was sent.' })
    expect(messageRefusal(null, 'Boom').detail).toBe('Boom Nothing was sent.')
    expect(messageRefusal('not_found', '').detail).toMatch(/Nothing was sent\./)
  })
})

describe('chat cards', () => {
  it('chips and button carry the count', () => {
    expect(previewChips({ will_apply: 3, kept_shared: 1 }, 'stop')).toEqual([
      { text: 'Will stop 3', tone: 'alert' },
      { text: 'Kept · shared 1', tone: 'neutral' },
    ])
    expect(previewChips({ will_apply: 0, kept_shared: 0 }, 'stop')).toEqual([])
    expect(previewButton('stop', 3)).toBe('Stop 3')
    expect(previewButton('pause', 2)).toBe('Pause 2')
    expect(previewButton('start', 1)).toBe('Start')
    expect(previewButton('message', 1)).toBe('Send')
  })

  it('names the start line and falls back to the default agent', () => {
    expect(startLine({ project: 'Project B', ticket: 'KAN-4 Fix it' })).toBe('Project B · KAN-4 Fix it · Default agent')
    expect(startLine({ project: null, agent: 'reviewer' })).toBe('reviewer')
  })

  it('writes the Activity section and the About chip from ids', () => {
    expect(activitySectionCopy('Project A').reads).toBe('It reads every project, agent and ticket here. What it would change comes back as a card for you to click.')
    expect(activitySectionCopy('Project A').intro).toMatch(/^Talking about Project A on this machine\./)
    const names = new Map([['p1', 'Project A']])
    expect(aboutLabel({ scope: 'project', project: 'p1' }, names)).toBe('About Project A')
    expect(aboutLabel({ scope: 'company' }, names)).toBe('About this machine')
    expect(aboutLabel({ scope: 'activity', activity: 'a' }, names)).toBe('About the selection')
  })
})
