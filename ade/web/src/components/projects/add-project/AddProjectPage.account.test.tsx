// @vitest-environment jsdom
/** A repository of the signed-in account, cloned with that account. */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const toasts = vi.hoisted(() => ({ add: vi.fn(), close: vi.fn() }))
vi.mock('@/components/ui/Toast', () => ({
  toastManager: toasts,
  stackedToast: (options: object) => options,
}))
vi.mock('@/lib/iii-client', async () => {
  const { client } = await import('./add-project-test-engine')
  return { getIiiClient: async () => client }
})
vi.mock('@/lib/function-presence', () => ({
  functionRegistered: async () => true,
}))

import { parseProjectClone } from '@/lib/backend/project-clone-status'
import { retryProjectClone } from '@/lib/backend/project-clones'
import { callsOf, engine, project, refusal } from './add-project-test-engine'
import {
  click,
  FULL,
  field,
  open,
  press,
  reset,
  row,
  rows,
  settle,
  spies,
  type,
} from './add-project-test-world'

/** What the last message in the corner says. */
const told = () => toasts.add.mock.lastCall?.[0]?.description

const WITH = 'shell::repository::clone-with-account'
const USE = 'Use your GitHub account'
const capabilities = { ...FULL, cloneWithAccount: true }
const web = { nameWithOwner: 'acme/web', url: 'https://github.com/acme/web' }

/** What the `ide` worker says of the clone, one answer after the other. */
function status(...answers: object[]) {
  engine.answers['shell::repository::status'] = () => ({
    clones: [answers.length > 1 ? answers.shift() : answers[0]],
  })
}

/** The page of the service, with a repository typed in. */
async function servicePage(host: object = {}) {
  await open({ capabilities, ...host })
  await click(row('GitHub repository'))
  await type('acme/web')
}

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  toasts.add.mockClear()
  await reset()
  localStorage.clear()
  engine.answers['github::repo::list'] = () => ({ value: [web] })
  engine.answers['github::repo::view'] = () => ({ value: web })
  engine.answers[WITH] = () => ({ clone: { id: 'c1' }, created: true })
  engine.answers['shell::repository::stop'] = () => ({ id: 'c1' })
  engine.answers['shell::repository::forget'] = () => ({ forgotten: true })
  status(
    { state: 'running', account: { worker: 'github' } },
    { state: 'running', account: { worker: 'github', login: 'ada' } },
  )
})
afterEach(reset)

const clone = async () => {
  await press('Enter')
  await settle(400)
}

describe('cloning with the account', () => {
  it('starts the clone, waits until it is let in, and gives the harness its key', async () => {
    await servicePage()
    expect(row(USE)?.getAttribute('aria-checked')).toBe('true')
    await clone()
    const [started] = callsOf(WITH)
    expect(started).toEqual({
      account: 'github',
      url: web.url,
      path: '/home/ada/web',
      key: expect.any(String),
    })
    expect(callsOf('shell::repository::status')).toHaveLength(2)
    expect(callsOf('harness::projects::clone')).toEqual([
      { url: web.url, path: '/home/ada/web', key: started.key },
    ])
    expect(callsOf('shell::repository::stop')).toEqual([])
    expect(spies.openProject).toHaveBeenCalled()
  })

  it('goes into the folder for projects, also out of the list', async () => {
    await open({ capabilities, projectsFolder: '~/code' })
    await click(row('GitHub repository'))
    await click(row('acme/web'))
    await settle(400)
    expect(callsOf(WITH)[0].path).toBe('/home/ada/code/web')
  })

  it.each([
    ['the ide worker', { code: 'S213', message: 'S213: not empty' }],
    [
      'the ide worker, for a second copy too',
      { code: 'S228', message: 'S228: it is this one' },
    ],
  ])('takes the next free number when %s says taken', async (_who, taken) => {
    const second = taken.code === 'S228'
    if (second)
      engine.answers['harness::projects::clone'] = (input: {
        second_copy?: boolean
        path?: string
      }) => {
        if (!input.second_copy)
          throw refusal('repository_exists', 'It is here already.', {
            project_id: 'web',
            project_name: 'web',
          })
        return { revision: 2, project: project('prj_two', input.path ?? '') }
      }
    engine.answers[WITH] = ({ path }: { path: string }) => {
      if (path === '/home/ada/web') throw taken
      return { clone: { id: 'c1' }, created: true }
    }
    await servicePage({ projects: [project('web', '/srv/web')] })
    await clone()
    if (second) {
      await click(row('Clone a second copy'))
      await settle(400)
    }
    expect(callsOf(WITH).at(-1)?.path).toBe('/home/ada/web-2')
    expect(callsOf('harness::projects::clone').at(-1)?.path).toBe(
      '/home/ada/web-2',
    )
    expect(spies.openProject).toHaveBeenCalled()
  })

  it('adds the folder that is this repository already, without the account', async () => {
    engine.answers[WITH] = () => {
      throw { code: 'S228', message: 'S228: it is this one' }
    }
    await servicePage()
    await clone()
    expect(callsOf(WITH)).toHaveLength(1)
    expect(callsOf('harness::projects::clone')).toEqual([
      { url: web.url, path: '/home/ada/web', key: expect.any(String) },
    ])
    expect(spies.openProject).toHaveBeenCalled()
  })

  it('uses this computer’s sign-in when asked to, also the next time', async () => {
    await servicePage()
    await click(row(USE))
    await clone()
    expect(callsOf(WITH)).toEqual([])
    expect(callsOf('harness::projects::clone')).toHaveLength(1)
    await reset()
    engine.answers['github::repo::view'] = () => ({ value: web })
    await servicePage()
    expect(row(USE)?.getAttribute('aria-checked')).toBe('false')
  })

  it('says at once that the account can’t be used, and goes without it then', async () => {
    const message = 'Give it a token, or clone without an account.'
    status({ state: 'failed', failure: { reason: 'login_refused', message } })
    await servicePage()
    await clone()
    expect(told()).toBe(message)
    expect(callsOf('harness::projects::clone')).toEqual([])
    expect(callsOf('shell::repository::forget')).toEqual([{ id: 'c1' }])
    expect(field().value).toBe('acme/web')
    await clone()
    expect(callsOf(WITH)).toHaveLength(1)
    expect(callsOf('harness::projects::clone')).toHaveLength(1)
    // Once there is a token, nobody has to turn it on again.
    await reset()
    engine.answers['github::repo::view'] = () => ({ value: web })
    await servicePage()
    expect(row(USE)?.getAttribute('aria-checked')).toBe('true')
  })

  it('keeps the account for a repository it can’t see, and asks anew', async () => {
    status({
      state: 'failed',
      failure: { reason: 'not_found', message: 'No.' },
    })
    await servicePage()
    await clone()
    await clone()
    const [first, second] = callsOf(WITH)
    expect(second.key).not.toBe(first.key)
  })

  it('ends a clone the harness wants no project for', async () => {
    engine.answers['harness::projects::clone'] = () => {
      throw refusal('repository_exists', 'It is here already.', {
        project_id: 'web',
        project_name: 'web',
      })
    }
    await servicePage({ projects: [project('web', '/srv/web')] })
    await clone()
    expect(callsOf('shell::repository::stop')).toEqual([{ id: 'c1' }])
    expect(callsOf('shell::repository::forget')).toEqual([{ id: 'c1' }])
    expect(rows()).toEqual(['Open web', 'Clone a second copy'])
  })

  it('leaves it running without a clear answer, and finds it by its key', async () => {
    engine.answers['harness::projects::clone'] = () => {
      throw refusal('ide_unavailable', 'The IDE worker did not answer.')
    }
    await servicePage()
    await clone()
    await clone()
    expect(callsOf('shell::repository::stop')).toEqual([])
    const [first, second] = callsOf(WITH)
    expect(second.key).toBe(first.key)
  })

  it('makes the folder for projects when it is missing', async () => {
    engine.answers[WITH] = () => {
      if (!engine.folders['/home/ada/shops'])
        throw { code: 'S211', message: 'S211: path not found' }
      return { clone: { id: 'c1' }, created: true }
    }
    await servicePage({ projectsFolder: '~/shops' })
    await clone()
    expect(callsOf('shell::fs::mkdir')).toEqual([
      { path: '/home/ada/shops', parents: true },
    ])
    expect(callsOf('harness::projects::clone')).toHaveLength(1)
  })

  it('is not used without the function, without a sign-in, or elsewhere', async () => {
    await servicePage({ capabilities: FULL })
    expect(rows()).not.toContain(USE)
    await reset()
    engine.answers['github::repo::list'] = () => {
      throw new Error('gh auth login required')
    }
    await servicePage()
    expect(rows()).not.toContain(USE)
    await clone()
    expect(callsOf(WITH)).toEqual([])
    await reset()
    const elsewhere = { ...web, url: 'https://git.example.com/acme/web' }
    engine.answers['github::repo::list'] = () => ({ value: [elsewhere] })
    engine.answers['github::repo::view'] = () => ({ value: elsewhere })
    await servicePage()
    await clone()
    expect(callsOf(WITH)).toEqual([])
    expect(callsOf('harness::projects::clone')).toHaveLength(1)
  })
})

it('is tried again by the page, as the harness can’t use the account', async () => {
  const wire = {
    id: 'c1',
    state: 'failed',
    revision: 4,
    started_at: 1,
    account: { worker: 'github', login: 'ada' },
  }
  engine.answers['shell::repository::retry'] = () => ({
    ...wire,
    state: 'waiting',
    revision: 5,
    started_at: 2,
  })
  const failed = project('prj_clone', '/home/ada/web', {
    clone: parseProjectClone(wire),
  })
  const again = await retryProjectClone(failed)
  expect(callsOf('shell::repository::retry')).toEqual([{ id: 'c1' }])
  expect(callsOf('harness::projects::retry-clone')).toEqual([])
  expect(again.clone).toMatchObject({ state: 'waiting', account: 'github' })
})

it('starts a new clone in the place of one the `ide` worker has lost', async () => {
  const wire = {
    id: 'c1',
    url: web.url,
    path: '/home/ada/web',
    state: 'interrupted',
    account: { worker: 'github', repository_id: 7 },
  }
  const lost = project('prj_clone', '/home/ada/web', {
    clone: parseProjectClone(wire),
  })
  engine.answers['shell::repository::retry'] = () => {
    throw refusal('S211', 'no c1')
  }
  engine.answers[WITH] = () => ({ clone: { id: 'c2' }, created: true })
  engine.answers['harness::projects::retry-clone'] = ({
    clone_id: id,
  }: {
    clone_id?: string
  }) => {
    if (!id) throw refusal('account_needed', 'Only the person can.')
    const clone = { id, state: 'running' } as never
    return { project: project('prj_clone', '/home/ada/web', { clone }) }
  }
  const again = await retryProjectClone(lost)
  expect(callsOf(WITH)).toEqual([
    {
      account: 'github',
      url: web.url,
      path: '/home/ada/web',
      key: 'prj_clone:c1',
      repository_id: 7,
    },
  ])
  expect(callsOf('harness::projects::retry-clone')).toEqual([
    { id: 'prj_clone' },
    { id: 'prj_clone', clone_id: 'c2' },
  ])
  expect(again.clone?.id).toBe('c2')
})

it.each([
  ['gitlab', web.url],
  ['github', 'https://github.com.example.org/acme/web'],
])('starts nothing for a stored %s at %s', async (worker, url) => {
  const wire = {
    id: 'c1',
    url,
    path: '/home/ada/web',
    state: 'interrupted',
    account: { worker, repository_id: 7 },
  }
  engine.answers['shell::repository::retry'] = () => {
    throw refusal('S211', 'no c1')
  }
  engine.answers['harness::projects::retry-clone'] = () => {
    throw refusal('account_needed', 'Only the person can.')
  }
  const lost = project('prj_clone', '/home/ada/web', {
    clone: parseProjectClone(wire),
  })
  await expect(retryProjectClone(lost)).rejects.toThrow("can't be used")
  expect(callsOf(WITH)).toEqual([])
})
