// @vitest-environment jsdom
import { act } from 'react'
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
vi.mock('@/lib/registry-search', () => ({
  readRegistrySearch: async () => 'automatic',
}))

import { callsOf, engine } from './add-project-test-engine'
import {
  button,
  click,
  FULL,
  field,
  goBack,
  open,
  press,
  reset,
  row,
  rows,
  shown,
  spies,
  type,
} from './add-project-test-world'

const NO_WORKERS = { ...FULL, repositorySources: [] }
const signedOut = () => {
  throw new Error('To get started, please run: gh auth login')
}
const toast = () => toasts.add.mock.lastCall?.[0]

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  toasts.add.mockClear()
  await reset()
})
afterEach(reset)

describe('a service nobody is signed in to', () => {
  beforeEach(() => {
    engine.answers['github::repo::list'] = signedOut
  })

  it('has a button that connects it and leaves the row alone', async () => {
    await open()
    expect(rows()).toContain('GitHub repository')
    await click(button('Connect: GitHub repository'))
    expect(spies.openWorkerSetup).toHaveBeenCalledWith('github')
    expect(field().placeholder).toBe('Search...')
  })

  it('clones a name from its public address, without a lookup', async () => {
    await open()
    await click(row('GitHub repository'))
    expect(shown()).toContain('Nobody is signed in to GitHub.')
    expect(button('Continue')).toBeDefined()
    await type('acme/web')
    await press('Enter')
    expect(shown()).toContain('https://github.com/acme/web.git')
    expect(field().value).toBe('~/web')
    await press('Enter')
    expect(callsOf('harness::projects::clone')[0]).toMatchObject({
      url: 'https://github.com/acme/web.git',
      path: '/home/ada/web',
    })
    expect(callsOf('github::repo::view')).toHaveLength(0)
  })

  it('takes Enter on the button for the button', async () => {
    await open()
    const connect = button('Connect: GitHub repository')
    const enter = new KeyboardEvent('keydown', {
      key: 'Enter',
      bubbles: true,
      cancelable: true,
    })
    await act(async () => {
      connect?.focus()
      connect?.dispatchEvent(enter)
    })
    // Nobody took it, so the browser clicks the button.
    expect(enter.defaultPrevented).toBe(false)
    expect(field().placeholder).toBe('Search...')
  })

  it('says so when only the lookup finds that out, and guesses no address', async () => {
    engine.answers['github::repo::view'] = signedOut
    await open({
      capabilities: {
        ...FULL,
        repositorySources: [
          { worker: 'github', canList: false, canSearch: false },
        ],
      },
    })
    await click(row('GitHub repository'))
    await type('acme/web')
    await press('Enter')
    expect(toast()).toMatchObject({ title: 'Repository lookup failed' })
    expect(shown()).not.toContain('https://github.com/acme/web.git')
  })
})

describe('a source that can’t be chosen', () => {
  it('is passed over by the keys', async () => {
    await open({ capabilities: { ...FULL, createRepositories: false } })
    expect(shown()).toContain('Needs the IDE worker, or a newer one.')
    // "New project" stands first; the first one lit is the one below it.
    await press('ArrowDown')
    await press('Enter')
    expect(field().placeholder).toBe('Enter Git clone URL')
  })
})

describe('a service without a worker', () => {
  it('has a button only when the worker can be added', async () => {
    engine.answers['engine::functions::list'] = () => ({
      functions: [{ function_id: 'compose::add' }],
    })
    engine.answers['ade::compose::search'] = () => ({
      workers: [{ name: 'github' }],
    })
    await open({ capabilities: NO_WORKERS })
    expect(rows().slice(-2)).toEqual(['GitHub repository', 'GitLab repository'])
    expect(button('Connect: GitLab repository')).toBeUndefined()
    await click(button('Connect: GitHub repository'))
    expect(spies.openWorkerSetup).toHaveBeenCalledWith('github')
  })

  it('takes a repository in a group of a group', async () => {
    await open({ capabilities: NO_WORKERS })
    await click(row('GitLab repository'))
    await type('acme/platform/web')
    await press('Enter')
    expect(shown()).toContain('https://gitlab.com/acme/platform/web.git')
    expect(field().value).toBe('~/web')
    await goBack()
    expect(field().value).toBe('acme/platform/web')
  })

  it('says what a name has to look like', async () => {
    await open({ capabilities: NO_WORKERS })
    await click(row('GitLab repository'))
    await type('web')
    await press('Enter')
    expect(toast()).toMatchObject({
      title: 'Repository name incomplete',
      description: 'Enter it as group/project, or enter its whole address.',
    })
    expect(field().value).toBe('web')
  })
})

describe('opened at a source', () => {
  it('begins there, with the list behind it', async () => {
    await open({ source: 'github' })
    expect(field().placeholder).toBe('Enter GitHub repository (owner/repo)')
    await goBack()
    expect(rows()).toContain('Git URL')
    await goBack()
    expect(spies.onExit).toHaveBeenCalledTimes(1)
  })

  it.each([
    ['new', 'Project name', ''],
    ['url', 'Enter Git clone URL', ''],
    ['local', 'Enter path (e.g. ~/projects/my-app)', '~/'],
  ])('%s has its own field', async (source, placeholder, value) => {
    await open({ source })
    expect(field().placeholder).toBe(placeholder)
    expect(field().value).toBe(value)
  })

  it.each([
    ['is unknown', 'sourcehut', FULL],
    ['can’t be used', 'github', { ...FULL, cloneProjects: false }],
  ])('shows the list when it %s', async (_why, source, capabilities) => {
    await open({ source, capabilities })
    expect(field().placeholder).toBe('Search...')
    expect(rows()).toContain('Local folder')
  })
})
