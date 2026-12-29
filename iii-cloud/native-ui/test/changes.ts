/** Every change a person makes, up to the last press, and what is said of each. For the tests of what became of them. */

import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { computer, farm, giveComputers } from './computers'
import { hold, type Worker, worker } from './fake'
import { giveInside, type Inside, inside } from './inside'
import { giveUp, rising } from './up'
import { type Json, world } from './world'

export const WRITE = 'iii-cloud::api::write'

/**
 * iii cloud under a connection that drops: the same key is the same change,
 * answered with what was said the first time. `took`: whether the first `times`
 * got there. Their answer never comes, either way.
 */
export function lossy(w: Worker, code: string, took: boolean, times = 1): Json[] {
  const did: Json[] = []
  const was = w.more[WRITE]
  const stored = new Map<unknown, unknown>()
  let asked = 0
  w.more[WRITE] = (p, h) => {
    const lost = ++asked <= times
    if ((!lost || took) && !stored.has(p.idempotency_key)) {
      did.push(p)
      stored.set(p.idempotency_key, was(p, h))
    }
    if (lost) throw new HostError(code, 'The connection dropped')
    return stored.get(p.idempotency_key)
  }
  return did
}

export interface Case {
  /** What was asked, after `No answer about`. */
  about: string
  /** What is said once it is seen that it was done. */
  done: string
  /** The same once it is seen that it wasn't, before `it didn’t go through`. */
  not: string
  page: [string, Record<string, string>]
  /** What is on the screen and in iii cloud before. */
  make?: () => Worker
  /** Up to the last press. */
  ask: (host: TestHost) => Promise<unknown>
  /** It would be a second one: the button that waits. */
  alone?: string
  /** Said at another place than in passing. */
  tag?: string
}
/** Where it is: whoever hears of it later may be looking at another one. */
const ON: Record<string, string> = {
  'cour-prod': 'courier production',
  'supp-prod': 'support production',
  'shop-prod': 'shop production',
}
/** How it is said later: with its environment, once. */
export const later = (c: Case, text: string): string => {
  const { id, env, to } = c.page[1]
  const on = ON[env ?? to ?? id]
  return !on || text.includes(on) ? text : `${on}: ${text}`
}
export const plain = (edit?: (of: Inside, w: Worker) => void) => () => {
  const of = inside()
  const w = giveInside(worker(world()), of)
  edit?.(of, w)
  return w
}
const APPROVED = plain((of, w) => {
  w.cloud.deployments['supp-prod'][0].plan_issues = []
  of.values['supp-prod'].CHAT_WEBHOOK_SECRET = { type: 'secret', value: 'made-up', at: 1, by: 'Ana' }
})
const oneBranch = () => {
  const w = worker(rising())
  for (const p of w.cloud.projects) if (p.name === 'shop') for (const e of p.envs) e.branch = 'main'
  const of = inside()
  of.values['shop-prod'].CARD_SIGNING_KEY = { type: 'secret', value: 'made-up', at: 1, by: 'Ana' }
  of.values['shop-prod'].GIFT_CARD_SIGNING_KEY = { type: 'secret', value: 'made-up', at: 1, by: 'Ana' }
  return giveUp(w, of) as Worker
}
export const CASES: Record<string, Case> = {
  'going back': {
    about: 'going back to #56',
    done: '#56 is coming back. #57 serves until it is live.',
    not: 'Couldn’t go back to #56',
    page: ['env', { id: 'cour-prod' }],
    ask: (host) => hold(host, 'back:cour-prod'),
    alone: 'back:cour-prod',
  },
  'a yes to a version that waits': {
    about: 'sending #88 again',
    done: 'You approved it. It goes up as #89',
    not: 'Couldn’t send #88 again',
    page: ['deploy', { env: 'supp-prod', id: 'dep-supp-prod-88' }],
    make: APPROVED,
    ask: (host) => hold(host, 'send:dep-supp-prod-88'),
    alone: 'send:dep-supp-prod-88',
  },
  'a restart': {
    about: 'restarting live',
    done: 'live restarts on courier production',
    not: 'Couldn’t restart live',
    page: ['machine', { id: 'cour-prod', group: 'live' }],
    ask: (host) => hold(host, 'restart'),
    alone: 'restart',
  },
  'another size': {
    about: 'the size of live',
    done: 'live gets 2 GiB on courier production',
    not: 'live keeps its size',
    page: ['machine', { id: 'cour-prod', group: 'live' }],
    ask: async (host) => {
      await host.slide('size', [2])
      await hold(host, 'resize')
    },
  },
  'what the workers are told': {
    about: 'applying the changes',
    done: 'courier production takes the changes',
    not: 'Nothing changed',
    page: ['config', { id: 'cour-prod' }],
    make: plain((of) => of.config['cour-prod'].draft.push(['notify', 'near_km', 1])),
    ask: (host) => hold(host, 'apply'),
  },
  'a new password': {
    about: 'Postgres’s new password',
    done: 'Postgres gets a new password. The old one works until everybody has it.',
    not: 'Postgres’s password stays',
    page: ['store', { id: 'cour-prod', store: 'store-main' }],
    ask: (host) => hold(host, 'change:store-main:main'),
  },
  'a value taken away': {
    about: 'taking WAREHOUSE_KEY away',
    done: 'shop production has no WAREHOUSE_KEY any more',
    not: 'shop production keeps WAREHOUSE_KEY',
    page: ['values', { id: 'shop-prod' }],
    ask: async (host) => {
      await host.press('plate:WAREHOUSE_KEY:shop-prod')
      await host.tick(50)
      await host.press('away')
      await hold(host, 'away-yes')
    },
  },
  'a stop': {
    about: 'stopping courier production',
    done: 'courier production is stopping',
    not: 'courier production goes on running',
    page: ['settings', { id: 'cour-prod' }],
    ask: async (host) => {
      await host.select('sentence:1', 'power' as never)
      await hold(host, 'power')
    },
  },
  'a setting': {
    about: 'the change',
    done: 'Saved. It counts from the next deploy on.',
    not: 'It stays as it was',
    page: ['settings', { id: 'cour-prod' }],
    ask: async (host) => {
      await host.select('sentence:0', 'timeout' as never)
      await host.type('word', '15')
      await host.press('save')
    },
  },
  'a new computer': {
    about: 'ana-box',
    done: 'ana-box is being made',
    not: 'ana-box isn’t made',
    page: ['computer-new', { team: 'team-acme' }],
    make: () => giveComputers(worker(world()), farm({ computers: [computer('studio')] })),
    ask: async (host) => {
      await host.type('name', 'ana-box')
      await host.press('make')
    },
    tag: 'failed',
    alone: 'make',
  },
  'a commit sent up': {
    about: 'sending b27e0d4 to shop production',
    done: 'shop production gets it as #215',
    not: 'Couldn’t send it',
    page: ['up', { project: 'shop', from: 'shop-stg', to: 'shop-prod' }],
    make: oneBranch,
    ask: (host) => hold(host, 'send-up'),
    alone: 'send-up',
  },
}
