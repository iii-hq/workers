/** What needs a person now (N11), and the page while nothing does (N12). */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { HostError } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { HOUR, MINUTE } from '../src/model/time'
import { at, CAUSES, look, NOW } from './data'
import { app, called, changed, fails, type Options, read, type World, world } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function root(w: World = world(), options: Options = {}) {
  host = await app(w, options)
  await host.mount('root')
}
const visible = (tag: string) => host.findAll(tag).length > 0

describe('what needs a person', () => {
  it('is what goes on and what came back, with what to do about each', async () => {
    await root()
    expect(read(host).slice(0, 2)).toEqual(['Sentinel', 'Friday 18 December · São Paulo time'])
    expect(read(host, 'hero')).toEqual(['2 problems need you', 'One is still going, one came back.'])
    expect(read(host, 'need:grp_smtp')).toEqual([
      'Still going',
      'new today, since 13:11',
      '9 errors',
      'SMTP 421 too many connections',
      'mailer · one every 9 min, the last one',
      'Find out why',
      'Silence',
    ])
    expect(host.find('need:grp_smtp').props?.tone).toBe('danger')
    expect(read(host, 'need:grp_wh')).toEqual([
      'Came back',
      'you closed it Monday',
      '41 errors',
      'warehouse-api sent no reply',
      'inventory · quiet since 11:30, as last Friday. The cause is found: inventory asks warehouse-api for all 40 items at the same moment, once each.',
      'See why and fix it',
      'Solved',
    ])
    expect(host.find('need:grp_wh').props?.tone).toBe('warning')
  })
})
