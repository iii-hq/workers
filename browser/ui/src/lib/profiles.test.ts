import type { ExtensionIii } from '@iii-dev/console-ui'
import { describe, expect, it, vi } from 'vitest'
import { clearAllBrowserData, listBrowserSessions, startBrowserSession } from './browser'
import {
  goneNotice,
  listBrowserProfiles,
  newProfileName,
  openProfileToAgents,
  profileBadge,
  removeBrowserProfile,
  sleepNotice,
  tabsOfProfile,
} from './profiles'

const answering = (answer: unknown) => {
  const call = vi.fn(async (_id: string, _payload?: unknown) => answer)
  return { iii: { call } as unknown as ExtensionIii, call }
}

const tab = {
  session_id: 'b1',
  url: 'https://example.com/',
  headless: true,
  created_ms: 0,
  last_used_ms: 0,
  console_entries: 0,
}

describe('new profile names', () => {
  it('counts up past the names there are, in any case', () => {
    const named = (...names: string[]) => names.map((name) => ({ name }))
    expect(newProfileName(named('Default'))).toBe('New profile')
    expect(newProfileName(named('Default', 'new PROFILE'))).toBe('New profile 2')
    expect(newProfileName(named('New profile', 'New profile 2'))).toBe('New profile 3')
  })
})

describe('the profile of a tab', () => {
  it('is named unless it is the default one, also when it is gone', () => {
    expect(profileBadge({})).toBeNull()
    expect(profileBadge({ profile: { id: 'a1', name: 'Work' } })).toBe('Work')
    expect(profileBadge({ profile: { id: 'a1' } })).toBe('Removed profile')
  })

  it('never costs the tab its place in the list', async () => {
    const { iii } = answering({
      sessions: [tab, { ...tab, session_id: 'b2', profile: 'Work', asleep_because: 7 }],
    })
    const sessions = await listBrowserSessions(iii)
    expect(sessions.map((s) => [s.session_id, s.profile])).toEqual([
      ['b1', undefined],
      ['b2', undefined],
    ])
  })
})

describe('what the worker is asked', () => {
  it('names a profile only when there is one', async () => {
    const { iii, call } = answering({ ...tab, ok: true, closed_pages: 0, profile_dir: '/p' })
    await startBrowserSession(iii, { preview: false })
    await startBrowserSession(iii, { profile: 'a1' })
    await clearAllBrowserData(iii)
    await clearAllBrowserData(iii, 'a1')
    expect(call.mock.calls.map(([, payload]) => payload)).toEqual([
      { preview: false, by: 'person' },
      { profile: 'a1', by: 'person' },
      { by: 'person' },
      { profile: 'a1', by: 'person' },
    ])
  })

  it('asks for the open tabs without removing anything', async () => {
    const { iii, call } = answering({ removed: false, name: 'Work', tabs: [tab] })
    expect(await tabsOfProfile(iii, 'a1')).toEqual([{ session_id: 'b1', url: tab.url }])
    expect(call).toHaveBeenLastCalledWith('browser::profiles::remove', { profile: 'a1' })
    await removeBrowserProfile(iii, 'a1')
    expect(call).toHaveBeenLastCalledWith('browser::profiles::remove', {
      profile: 'a1',
      confirm: true,
    })
  })

  it('hears how many recordings stopped with a profile closed to agents', async () => {
    const { iii, call } = answering({ profile: {}, recordings_stopped: ['b1', 'b2'] })
    expect(await openProfileToAgents(iii, 'a1', false)).toBe(2)
    expect(call).toHaveBeenLastCalledWith('browser::profiles::set-agents', {
      profile: 'a1',
      agents: false,
    })
    expect(await openProfileToAgents(answering(undefined).iii, 'a1', true)).toBe(0)
  })

  it('has no list from a worker without profiles', async () => {
    await expect(listBrowserProfiles(answering(undefined).iii)).rejects.toThrow()
  })
})

describe('tabs that nobody left alone', () => {
  const profile = { id: 'a1', name: 'Work' }
  const event = { session_id: 'b1', active: false }

  it('went to sleep: says why, and for which profile', () => {
    const said = (payload: object) => sleepNotice({ ...event, ...payload })?.asleep
    expect(said({ asleep_because: 'make_room', profile })).toContain('"Work" went to sleep')
    expect(said({ asleep_because: 'make_room' })).toContain('"Default" went to sleep')
    expect(said({ asleep_because: 'crashed', profile })).toContain('crashed for "Work"')
    expect(said({ asleep_because: 'crashed' })).toContain('crashed for "Default"')
  })

  it('were incognito: says that they are gone, not asleep', () => {
    expect(goneNotice({ session_id: 'b2', reason: 'make_room' })?.gone).toContain('closed')
    expect(goneNotice({ session_id: 'b2', reason: 'crashed' })?.gone).toContain('are gone')
  })

  it('is silent about every other change', () => {
    expect(sleepNotice(event)).toBeNull()
    expect(sleepNotice({ session_id: 'b1', active: true, title: 'Inbox' })).toBeNull()
    expect(sleepNotice({ active: false, asleep_because: 'later' })).toBeNull()
    expect(sleepNotice(null)).toBeNull()
    for (const reason of ['stopped', 'idle', 'expired']) {
      expect(goneNotice({ session_id: 'b1', reason })).toBeNull()
    }
  })
})
