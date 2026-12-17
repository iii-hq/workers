import { describe, expect, it } from 'vitest'
import {
  cloudOrigin,
  cloudSetupAccountMatches,
  cloudSetupContextFromEvent,
  parseCloudSetupContext,
} from '../CloudSetup'
import { startStatus } from '../fixtures/start'

describe('cloud setup handoff', () => {
  it('accepts only a project message with the three cloud ids', () => {
    expect(
      parseCloudSetupContext({
        type: 'iii-cloud:project',
        userId: 'user-1',
        teamId: 'team-1',
        projectId: 'project-1',
        environmentId: 'environment-1',
        starter: true,
        ignored: 'value',
      }),
    ).toEqual({
      type: 'iii-cloud:project',
      userId: 'user-1',
      teamId: 'team-1',
      projectId: 'project-1',
      environmentId: 'environment-1',
      starter: true,
    })
    expect(parseCloudSetupContext({ type: 'iii-cloud:project', teamId: 'team-1' })).toBeNull()
    expect(
      parseCloudSetupContext({ type: 'other', userId: 'u', teamId: 't', projectId: 'p', environmentId: 'e' }),
    ).toBeNull()
  })

  it('derives one exact message origin from the worker cloud URL', () => {
    expect(cloudOrigin('https://cloud.iii.dev/device')).toBe('https://cloud.iii.dev')
    expect(cloudOrigin('not a URL')).toBeNull()
  })

  it('rejects project context from another window or origin', () => {
    const opener = {} as WindowProxy
    const data = {
      type: 'iii-cloud:project',
      userId: 'user-1',
      teamId: 'team-1',
      projectId: 'project-1',
      environmentId: 'environment-1',
    }
    expect(
      cloudSetupContextFromEvent(
        { source: opener, origin: 'https://cloud.iii.dev', data },
        opener,
        'https://cloud.iii.dev',
      ),
    ).toEqual(data)
    expect(
      cloudSetupContextFromEvent(
        { source: {} as WindowProxy, origin: 'https://cloud.iii.dev', data },
        opener,
        'https://cloud.iii.dev',
      ),
    ).toBeNull()
    expect(
      cloudSetupContextFromEvent(
        { source: opener, origin: 'https://example.test', data },
        opener,
        'https://cloud.iii.dev',
      ),
    ).toBeNull()
  })

  it('keeps the handoff bound to the signed-in user and team', () => {
    const context = {
      type: 'iii-cloud:project' as const,
      userId: startStatus.connection.user!.id,
      teamId: startStatus.connection.teams[0]!.id,
      projectId: 'project-1',
      environmentId: 'environment-1',
    }
    expect(cloudSetupAccountMatches(startStatus, context)).toBe(true)
    expect(cloudSetupAccountMatches(startStatus, { ...context, userId: 'another-user' })).toBe(false)
    expect(cloudSetupAccountMatches(startStatus, { ...context, teamId: 'another-team' })).toBe(false)
  })
})
