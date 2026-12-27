import { describe, expect, it } from 'vitest'
import {
  type ChatCapabilities,
  NO_CHAT_CAPABILITIES,
} from '@/lib/chat-capabilities'
import {
  listProjectSources,
  type ProjectSource,
  type ProjectSourcesInput,
  servicesWithoutWorker,
} from './sources'

const FULL: ChatCapabilities = {
  ...NO_CHAT_CAPABILITIES,
  loaded: true,
  projects: true,
  cloneProjects: true,
  createNewProjects: true,
  cloneRepositories: true,
  createRepositories: true,
}
const running = (...workers: string[]): ChatCapabilities => ({
  ...FULL,
  repositorySources: workers.map((worker) => ({
    worker,
    canList: true,
    canSearch: true,
  })),
})
const signedOut = {
  repositories: [],
  isPending: false,
  error: 'not logged in',
  signIn: true,
}
const ALWAYS = ['new', 'local', 'url', 'github', 'gitlab']
const ids = (input: ProjectSourcesInput) =>
  listProjectSources(input).map(({ id }) => id)
const source = (input: ProjectSourcesInput, id: string) =>
  listProjectSources(input).find((each) => each.id === id) as ProjectSource

describe('every source is listed', () => {
  it.each<[string, ChatCapabilities]>([
    ['without a worker for any service', FULL],
    ['with a worker for each', running('github', 'gitlab')],
    [
      'with an older harness',
      { ...FULL, cloneProjects: false, createNewProjects: false },
    ],
    [
      'with an older IDE worker, or none',
      { ...FULL, cloneRepositories: false, createRepositories: false },
    ],
    ['before the engine’s functions are known', NO_CHAT_CAPABILITIES],
  ])('%s', (_when, capabilities) => {
    expect(ids({ capabilities })).toEqual(ALWAYS)
  })

  it('and any other service there is a worker for', () => {
    expect(ids({ capabilities: running('forgejo') })).toEqual([
      'new',
      'local',
      'url',
      'forgejo',
      'github',
      'gitlab',
    ])
  })
})

describe('a service', () => {
  it('is asked by its worker', () => {
    expect(source({ capabilities: running('github') }, 'github')).toMatchObject(
      {
        title: 'GitHub repository',
        description: 'Clone GitHub owner/repo',
        ready: true,
        connect: null,
        byAddress: false,
      },
    )
  })

  it('works by address while nobody is signed in, and can be connected', () => {
    expect(
      source(
        { capabilities: running('github'), lists: { github: signedOut } },
        'github',
      ),
    ).toMatchObject({
      description:
        'Clone owner/repo from github.com with this computer’s Git sign-in',
      ready: true,
      hint: 'Nobody is signed in to GitHub. A name is looked for at github.com.',
      connect: 'github',
      byAddress: true,
    })
  })

  it('works by address without a worker; the button needs one to add', () => {
    const input = { capabilities: FULL, installable: new Set(['github']) }
    expect(source(input, 'github')).toMatchObject({
      ready: true,
      hint: 'There is no GitHub worker here. A name is looked for at github.com.',
      connect: 'github',
      byAddress: true,
    })
    expect(source(input, 'gitlab')).toMatchObject({
      description:
        'Clone group/project from gitlab.com with this computer’s Git sign-in',
      ready: true,
      connect: null,
      byAddress: true,
    })
  })

  it('has to be connected where nobody knows its host', () => {
    expect(
      source(
        { capabilities: running('forgejo'), lists: { forgejo: signedOut } },
        'forgejo',
      ),
    ).toMatchObject({
      ready: false,
      description: 'Nobody is signed in to Forgejo / Gitea.',
      connect: 'forgejo',
    })
  })

  it('that can’t be chosen comes after those that can', () => {
    const list = ids({
      capabilities: running('forgejo'),
      lists: { forgejo: signedOut },
    })
    expect(list).toEqual([...ALWAYS, 'forgejo'])
  })

  it('never says that it is connected', () => {
    for (const input of [
      { capabilities: FULL },
      { capabilities: running('github', 'gitlab') },
      { capabilities: running('github'), lists: { github: signedOut } },
    ])
      expect(JSON.stringify(listProjectSources(input))).not.toMatch(
        /connected|signed in as/i,
      )
  })
})

describe('what is missing', () => {
  const needs = (capabilities: ChatCapabilities) =>
    listProjectSources({ capabilities, installable: new Set(['github']) })
      .filter(({ ready }) => !ready)
      .map(({ id, description, connect }) => [id, description, connect])

  it('is a newer harness', () => {
    const hint = 'Needs a newer harness.'
    expect(
      needs({ ...FULL, cloneProjects: false, createNewProjects: false }),
    ).toEqual([
      ['new', hint, 'harness'],
      ['url', hint, 'harness'],
      ['github', hint, 'harness'],
      ['gitlab', hint, 'harness'],
    ])
  })

  it('is the IDE worker', () => {
    const hint = 'Needs the IDE worker, or a newer one.'
    expect(needs({ ...FULL, cloneRepositories: false })).toEqual([
      ['url', hint, 'ide'],
      ['github', hint, 'ide'],
      ['gitlab', hint, 'ide'],
    ])
    expect(needs({ ...FULL, createRepositories: false })).toEqual([
      ['new', hint, 'ide'],
    ])
  })

  it('isn’t claimed before the engine’s functions are known', () => {
    const list = listProjectSources({ capabilities: NO_CHAT_CAPABILITIES })
    expect(list.filter(({ ready }) => ready).map(({ id }) => id)).toEqual([
      'local',
    ])
    for (const { hint, connect } of list)
      expect([hint, connect]).toEqual([null, null])
  })
})

it('names the services without a worker, once that is known', () => {
  expect(servicesWithoutWorker(running('github'))).toEqual(['gitlab'])
  expect(servicesWithoutWorker(NO_CHAT_CAPABILITIES)).toEqual([])
})
