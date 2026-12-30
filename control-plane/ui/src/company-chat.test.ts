import { describe, expect, it } from 'vitest'
import { aboutLabel, activitySectionCopy, messageRefusal } from './company'

describe('message refusals', () => {
  it('says the harness is disconnected and that nothing was sent', () => {
    expect(messageRefusal('provider_unavailable', '')).toEqual({ headline: "It didn't take the message", detail: 'Its harness is disconnected. Nothing was sent.' })
    expect(messageRefusal(null, 'Boom').detail).toBe('Boom Nothing was sent.')
    expect(messageRefusal('not_found', '').detail).toMatch(/Nothing was sent\./)
  })
})

describe('chat cards', () => {
  it('writes the Activity section and the About chip from ids', () => {
    expect(activitySectionCopy('Project A').reads).toBe('It reads every project, agent and ticket here, and does what you ask. Each change comes back as a card with a link to it.')
    expect(activitySectionCopy('Project A').intro).toMatch(/^Talking about Project A on this machine\./)
    const names = new Map([['p1', 'Project A']])
    expect(aboutLabel({ scope: 'project', project: 'p1' }, names)).toBe('About Project A')
    expect(aboutLabel({ scope: 'company' }, names)).toBe('About this machine')
    expect(aboutLabel({ scope: 'activity', activity: 'a' }, names)).toBe('About the selection')
  })
})
