import { beforeEach, describe, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import {
  loadProjectPicture,
  parseProjectIcon,
  parseProjectIconKinds,
  projectPicture,
  resetProjectPicturesForTests,
  subscribeProjectPictures,
} from './project-icon'
import {
  describeProjectError,
  parseProject,
  parseProjectList,
  updateProject,
} from './projects'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

const PNG = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUg=='

describe('reading an icon', () => {
  it.each([
    [
      { kind: 'emoji', emoji: '🦆', more: 1 },
      { kind: 'emoji', emoji: '🦆' },
    ],
    [
      { kind: 'symbol', name: 'git-branch' },
      { kind: 'symbol', name: 'git-branch' },
    ],
    [
      { kind: 'picture', version: 'ab12', data: PNG },
      { kind: 'picture', version: 'ab12' },
    ],
    [
      { kind: 'letters', text: 'AW' },
      { kind: 'letters', text: 'AW' },
    ],
    [{ kind: 'folder', color: 'teal' }, { kind: 'folder' }],
  ])('keeps %j', (raw, icon) => {
    expect(parseProjectIcon(raw)).toEqual(icon)
    expect(parseProject({ id: 'p', icon: raw })?.icon).toEqual(icon)
  })

  it.each([
    [undefined],
    [null],
    ['🦆'],
    [{ kind: 'video', url: 'x' }],
    [{ kind: 'emoji' }],
    [{ kind: 'emoji', emoji: 'x'.repeat(65) }],
    [{ kind: 'symbol', name: 3 }],
    [{ kind: 'picture', data: PNG }],
    [{ kind: 'letters' }],
    [{ kind: 'letters', text: 'ABC' }],
    [{ kind: 'letters', text: '<b>' }],
  ])('has none in %j', (raw) => {
    expect(parseProjectIcon(raw)).toBeUndefined()
    expect(parseProject({ id: 'p', icon: raw })).not.toHaveProperty('icon')
  })

  it('reads the kinds a harness takes, and none from an older one', () => {
    expect(parseProjectIconKinds(['picture', 'emoji', 'video'])).toEqual([
      'emoji',
      'picture',
    ])
    expect(parseProjectList({ projects: [] }).iconKinds).toEqual([])
    expect(
      parseProjectList({ projects: [], icon_kinds: ['emoji'] }).iconKinds,
    ).toEqual(['emoji'])
  })

  it('puts bad_icon under the icon', () => {
    const context = { name: 'x', folders: [] }
    expect(
      describeProjectError(
        new Error('{"code":"bad_icon","message":"Choose one emoji."}'),
        context,
      ),
    ).toEqual({ field: 'icon', message: 'Choose one emoji.' })
    expect(
      describeProjectError(new Error('{"code":"bad_icon"}'), context).field,
    ).toBe('icon')
  })
})

describe('calls', () => {
  const call = vi.fn()
  beforeEach(() => {
    call.mockReset()
    resetProjectPicturesForTests()
    vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  })

  it('an update sends the icon only when it is given', async () => {
    call.mockResolvedValue({ project: { id: 'p' }, moved: 0 })
    await updateProject({ id: 'p', name: 'x' })
    expect(call.mock.lastCall?.[1]).toEqual({ id: 'p', name: 'x' })
    await updateProject({ id: 'p', icon: { kind: 'none' } })
    expect(call.mock.lastCall?.[1]).toEqual({ id: 'p', icon: { kind: 'none' } })
  })

  it('asks once per project and version', async () => {
    call.mockResolvedValue({ version: 'v1', data: PNG })
    const changed = vi.fn()
    const off = subscribeProjectPictures(changed)
    await Promise.all([
      loadProjectPicture('p', 'v1'),
      loadProjectPicture('p', 'v1'),
    ])
    await loadProjectPicture('p', 'v1')
    expect(call.mock.calls).toEqual([['harness::projects::icon', { id: 'p' }]])
    expect(projectPicture('p', 'v1')).toBe(PNG)
    expect(changed).toHaveBeenCalledTimes(1)
    await loadProjectPicture('other', 'v1')
    call.mockResolvedValue({ version: 'v2', data: PNG })
    await loadProjectPicture('p', 'v2')
    expect(call).toHaveBeenCalledTimes(3)
    off()
  })

  it.each([
    ['no picture', null],
    ['markup', 'data:image/svg+xml;base64,PHN2Zz4='],
    ['an address', 'https://example.com/logo.png'],
    ['something behind the bytes', `${PNG}"><script>`],
  ])('shows none for %s', async (_, data) => {
    call.mockResolvedValue({ version: 'v1', data })
    await loadProjectPicture('p', 'v1')
    expect(projectPicture('p', 'v1')).toBeNull()
  })

  it('keeps a picture changed meanwhile under its own version', async () => {
    call.mockResolvedValue({ version: 'v2', data: PNG })
    await loadProjectPicture('p', 'v1')
    expect(projectPicture('p', 'v1')).toBeUndefined()
    expect(projectPicture('p', 'v2')).toBe(PNG)
    await loadProjectPicture('p', 'v2')
    expect(call).toHaveBeenCalledTimes(1)
  })

  it('does not ask again for a project that is gone', async () => {
    vi.useFakeTimers()
    const off = subscribeProjectPictures(() => {})
    try {
      call.mockRejectedValue({
        code: 'invocation_failed',
        message: 'handler error: {"code":"not_found","message":"no project p"}',
      })
      await loadProjectPicture('p', 'v1')
      await vi.advanceTimersByTimeAsync(300_000)
      expect(call).toHaveBeenCalledTimes(1)
    } finally {
      off()
      vi.useRealTimers()
    }
  })

  it('says nothing of a version whose picture was taken away', async () => {
    call.mockResolvedValue({ version: null, data: null })
    await loadProjectPicture('p', 'v1')
    expect(projectPicture('p', 'v1')).toBeUndefined()
    // The same file, picked again, is the same version.
    call.mockResolvedValue({ version: 'v1', data: PNG })
    await loadProjectPicture('p', 'v1')
    expect(projectPicture('p', 'v1')).toBe(PNG)
  })
})
