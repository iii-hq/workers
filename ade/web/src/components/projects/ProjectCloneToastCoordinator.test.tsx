// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const mocks = vi.hoisted(() => ({
  add: vi.fn(),
  update: vi.fn(),
  close: vi.fn(),
  call: vi.fn(),
  observers: [] as ((event: unknown) => void)[],
  connection: (_state: string) => {},
}))
vi.mock('@/components/ui/Toast', () => ({
  toastManager: { add: mocks.add, update: mocks.update, close: mocks.close },
  stackedToast: (options: object) => options,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'b',
    call: mocks.call,
    on: (_id: string, heard: (event: unknown) => void) => {
      mocks.observers.push(heard)
      return () => {}
    },
    observe: () => () => {},
    addConnectionStateListener: (heard: (state: string) => void) => {
      mocks.connection = heard
      return () => {}
    },
  }),
}))

import { useProjectCloneBanner } from '@/components/chat/useProjectCloneBanner'
import {
  seedChatProjectsForTests,
  useChatProjects,
} from '@/hooks/use-chat-projects'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { cloneQuietMs, resetProjectClonesForTests } from '@/lib/project-clones'
import { ProjectCloneToastCoordinator } from './ProjectCloneToastCoordinator'

const clone = (more: object = {}) => ({
  id: 'c1',
  url: 'https://example.com/acme/web.git',
  path: '/home/ada/web',
  state: 'running',
  revision: 1,
  stage: 'receiving',
  percent: 10,
  heard_at: 1,
  started_at: 1,
  ...more,
})
const web = (more: object = {}) => ({
  id: 'web',
  name: 'web',
  color: 'teal',
  folders: ['/home/ada/web'],
  ...more,
})

let list = { revision: 1, projects: [web({ clone: clone() })] as object[] }
let root: Root
const opened = vi.fn()

function Banner() {
  const { projects } = useChatProjects()
  const { projectCloneBanner, projectCloneSendBlockReason } =
    useProjectCloneBanner(projects[0] ?? null)
  return (
    <div data-blocked={projectCloneSendBlockReason ?? ''}>
      {projectCloneBanner}
    </div>
  )
}

const wait = (ms: number) => act(async () => vi.advanceTimersByTimeAsync(ms))
const show = async (banner = false) => {
  await act(async () =>
    root.render(
      <>
        <ProjectCloneToastCoordinator enabled onOpenProject={opened} />
        {banner ? <Banner /> : null}
      </>,
    ),
  )
  await wait(0)
}
const tell = async (event: object) => {
  await act(async () => {
    for (const heard of mocks.observers)
      heard({ revision: 1, project_id: 'web', change: 'updated', ...event })
  })
  await wait(200)
}
const listed = () =>
  mocks.call.mock.calls.filter(([id]) => id === 'harness::projects::list')
    .length
const banner = () => document.querySelector('[data-blocked]') as HTMLElement

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  for (const mock of [mocks.add, mocks.update, mocks.close, opened])
    mock.mockReset()
  mocks.add.mockReturnValue('toast')
  mocks.observers.length = 0
  list = { revision: 1, projects: [web({ clone: clone() })] }
  mocks.call.mockReset().mockImplementation(async (id: string) => {
    if (id === 'harness::projects::list') return list
    return { revision: 1, project: list.projects[0] }
  })
  setChatCapabilitiesForTests({ projects: true })
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  // The store outlives what shows it.
  seedChatProjectsForTests(null)
  resetProjectClonesForTests()
  setChatCapabilitiesForTests({ projects: false })
  document.body.replaceChildren()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('a clone', () => {
  it('moves on without listing the projects again', async () => {
    await show()
    const before = listed()
    expect(mocks.add.mock.lastCall?.[0]).toMatchObject({
      type: 'loading',
      title: 'Cloning web',
      description: 'Receiving objects · 10%',
    })
    await tell({
      clone: clone({
        revision: 2,
        percent: 60,
        received_bytes: 3 * 1024 * 1024,
        bytes_per_second: 1024 * 1024,
      }),
    })
    expect(mocks.update.mock.lastCall?.[1].description).toBe(
      'Receiving objects · 60% · 3.0 mb · 1.0 mb/s',
    )
    // An older one, late.
    await tell({ clone: clone({ revision: 1, percent: 20 }) })
    expect(mocks.update).toHaveBeenCalledTimes(1)
    expect(listed()).toBe(before)
  })

  it('is said to be there when it is done, and opens', async () => {
    await show()
    list = { revision: 2, projects: [web()] }
    await tell({ revision: 2 })
    const [, options] = mocks.update.mock.lastCall ?? []
    expect(options).toMatchObject({ type: 'success', title: 'Cloned web' })
    options.actionProps.onClick()
    expect(opened).toHaveBeenCalledWith(expect.objectContaining({ id: 'web' }))
  })

  it('says what the person has to know of the repository', async () => {
    await show(true)
    list = {
      revision: 2,
      projects: [
        web({
          repository: {
            submodules: ['lib/a'],
            submodule_count: 1,
            placeholders: 2,
          },
        }),
      ],
    }
    await tell({ revision: 2 })
    expect(mocks.add.mock.lastCall?.[0]).toMatchObject({
      type: 'warning',
      description:
        '1 part comes from other repositories and was not fetched: lib/a. 2 files are only a placeholder, because Git LFS did not download them.',
    })
  })

  it('says after 20 seconds that nothing moves', async () => {
    await show()
    await wait(26_000)
    expect(mocks.update.mock.lastCall?.[1].description).toBe(
      'Receiving objects · 10% · Stalled',
    )
  })

  it('counts the silence from when it began, not from when the window was opened', async () => {
    list = { revision: 1, projects: [] }
    await show()
    await wait(60_000)
    list = { revision: 2, projects: [web({ clone: clone() })] }
    await tell({ revision: 2 })
    await wait(6_000)
    const said = [
      ...mocks.add.mock.calls.map(([options]) => options),
      ...mocks.update.mock.calls.map(([, options]) => options),
    ].map((options) => options.description)
    expect(said).toEqual(['Receiving objects · 10%'])
  })

  it('begins another silence with another attempt, whatever its revision', async () => {
    expect(cloneQuietMs(clone())).toBe(0)
    await wait(30_000)
    expect(cloneQuietMs(clone())).toBe(30_000)
    expect(cloneQuietMs(clone({ started_at: 2 }))).toBe(0)
  })

  it('that ended while the connection was away is done once it is back', async () => {
    await show(true)
    expect(banner().dataset.blocked).toBe('Cloning repository')
    list = { revision: 2, projects: [web()] }
    await act(async () => mocks.connection('reconnecting'))
    await act(async () => mocks.connection('connected'))
    await wait(200)
    expect(banner().dataset.blocked).toBe('')
  })

  it('is looked at once more after a silence, and only once', async () => {
    await show(true)
    const before = listed()
    await wait(120_000)
    expect(listed()).toBe(before + 1)
    list = { revision: 2, projects: [web()] }
    await tell({ clone: clone({ revision: 2, stage: 'finishing' }) })
    await wait(21_000)
    expect(banner().dataset.blocked).toBe('')
  })

  it('stays closed when the first word of it didn’t know its start', async () => {
    const unknown = clone({ state: 'unknown', revision: 0 })
    list = { revision: 1, projects: [web({ clone: unknown })] }
    await show()
    expect(mocks.add).toHaveBeenCalledTimes(1)
    const [{ onClose }] = mocks.add.mock.lastCall ?? []
    await act(async () => onClose())
    await tell({ clone: clone({ revision: 3, started_at: 2 }) })
    expect(mocks.add).toHaveBeenCalledTimes(1)
    expect(mocks.update).not.toHaveBeenCalled()
    // Another attempt is something new.
    await tell({ clone: clone({ revision: 4, started_at: 99 }) })
    expect(mocks.add).toHaveBeenCalledTimes(2)
  })

  it('stays closed when nobody knows how far it is', async () => {
    await show()
    const [{ onClose }] = mocks.add.mock.lastCall ?? []
    await act(async () => onClose())
    // The harness's own word has another start than the worker's.
    await tell({
      clone: clone({ state: 'unknown', revision: 0, started_at: 9 }),
    })
    await tell({ clone: clone({ revision: 3, percent: 50 }) })
    expect(mocks.add).toHaveBeenCalledTimes(1)
    expect(mocks.update).not.toHaveBeenCalled()
    // A failure is something new to say.
    await tell({ clone: clone({ revision: 4, state: 'failed' }) })
    expect(mocks.add.mock.lastCall?.[0]).toMatchObject({ type: 'error' })
  })

  it('can be removed while nobody knows how far it is', async () => {
    await show(true)
    const remove = () =>
      [...banner().querySelectorAll('button')].find(
        (each) => each.textContent === 'Remove project',
      )
    expect(remove()).toBeUndefined()
    await tell({
      clone: clone({ state: 'unknown', revision: 0, started_at: 9 }),
    })
    expect(banner().textContent).toContain('Cancel')
    await act(async () => remove()?.click())
    expect(mocks.call).toHaveBeenCalledWith('harness::projects::delete', {
      id: 'web',
    })
  })

  it('tried again is not taken back by an older answer', async () => {
    const failed = clone({ revision: 4, state: 'failed' })
    list = { revision: 1, projects: [web({ clone: failed })] }
    await show(true)
    let answer: (value: unknown) => void = () => {}
    mocks.call.mockImplementation((id: string) =>
      id === 'harness::projects::retry-clone'
        ? new Promise((resolve) => {
            answer = resolve
          })
        : Promise.resolve(list),
    )
    const retry = [...banner().querySelectorAll('button')].find(
      (each) => each.textContent === 'Retry',
    )
    await act(async () => retry?.click())
    await tell({ clone: clone({ revision: 6, started_at: 9 }) })
    expect(banner().dataset.blocked).toBe('Cloning repository')
    // Another attempt's time doesn't make it newer.
    await tell({ clone: failed })
    await act(async () =>
      answer({ revision: 1, project: web({ clone: failed }) }),
    )
    expect(banner().dataset.blocked).toBe('Cloning repository')
  })

  it('that failed says why, and can be tried again or removed', async () => {
    await show()
    await tell({
      clone: clone({
        revision: 2,
        state: 'failed',
        failure: { reason: 'no_network', message: 'There is no network.' },
      }),
    })
    const [, options] = mocks.update.mock.lastCall ?? []
    expect(options).toMatchObject({
      type: 'error',
      title: 'Failed to clone web',
      description: 'There is no network.',
    })
    await act(async () => options.actionProps.onClick())
    expect(mocks.call).toHaveBeenCalledWith('harness::projects::retry-clone', {
      id: 'web',
    })
    await act(async () => options.data.secondaryActionProps.onClick())
    expect(mocks.call).toHaveBeenCalledWith('harness::projects::delete', {
      id: 'web',
    })
  })

  it('stays out of the corner while its chat is on screen', async () => {
    await show(true)
    expect(mocks.add.mock.calls.length).toBe(mocks.close.mock.calls.length)
    expect(banner().dataset.blocked).toBe('Cloning repository')
    expect(banner().textContent).toContain('Cloning web')
    await act(async () => banner().querySelector('button')?.click())
    expect(mocks.call).toHaveBeenCalledWith('harness::projects::stop-clone', {
      id: 'web',
    })
    await tell({ clone: clone({ revision: 3, state: 'interrupted' }) })
    expect(banner().dataset.blocked).toBe('Repository not cloned')
    expect(banner().textContent).toContain('The clone was interrupted.')
    list = { revision: 2, projects: [web()] }
    await tell({ revision: 2 })
    expect(banner().dataset.blocked).toBe('')
    expect(banner().textContent).toBe('')
  })
})
