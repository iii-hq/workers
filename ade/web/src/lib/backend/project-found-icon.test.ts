import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  foundDarkProjectIcon,
  foundProjectIcon,
  loadFoundProjectIcon,
  resetFoundIconsForTests,
  subscribeFoundIcons,
} from './project-found-icon'

const engine = vi.hoisted(() => ({ call: vi.fn() }))
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => engine }))

const PNG = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUg=='
const SVG = 'data:image/svg+xml;base64,PHN2Zz48L3N2Zz4='
const MINUTE = 60_000
const folders = ['/work/acme', '/work/acme-api']
let off = () => {}

beforeEach(() => {
  vi.useFakeTimers()
  engine.call.mockReset()
  engine.call.mockResolvedValue({ version: 'v1', data: PNG, path: '/x' })
  setChatCapabilitiesForTests({ projectIcons: true })
  off = subscribeFoundIcons(() => {})
})
afterEach(() => {
  off()
  resetFoundIconsForTests()
  setChatCapabilitiesForTests(null)
  vi.useRealTimers()
})

describe('the icon in a repository', () => {
  it('is asked for once by many', async () => {
    expect(foundProjectIcon(folders)).toBeUndefined()
    await Promise.all([
      loadFoundProjectIcon(folders),
      loadFoundProjectIcon([...folders]),
    ])
    await loadFoundProjectIcon(folders)
    expect(engine.call.mock.calls).toEqual([
      ['shell::workspace::icon', { folders }],
    ])
    expect(foundProjectIcon([...folders])).toBe(PNG)
    // Other folders can have another one.
    expect(foundProjectIcon(['/work/acme'])).toBeUndefined()
  })

  it('is asked for again after ten minutes, with the version there is', async () => {
    await loadFoundProjectIcon(folders)
    vi.advanceTimersByTime(9 * MINUTE)
    await loadFoundProjectIcon(folders)
    expect(engine.call).toHaveBeenCalledTimes(1)

    vi.advanceTimersByTime(MINUTE)
    engine.call.mockResolvedValue({ version: 'v1', data: null })
    await loadFoundProjectIcon(folders)
    expect(engine.call.mock.lastCall?.[1]).toEqual({ folders, version: 'v1' })
    expect(foundProjectIcon(folders)).toBe(PNG)

    vi.advanceTimersByTime(10 * MINUTE)
    engine.call.mockResolvedValue({ version: 'v2', data: SVG })
    await loadFoundProjectIcon(folders)
    expect(foundProjectIcon(folders)).toBe(SVG)

    vi.advanceTimersByTime(10 * MINUTE)
    engine.call.mockResolvedValue({ version: null, data: null, path: null })
    await loadFoundProjectIcon(folders)
    expect(foundProjectIcon(folders)).toBeNull()
  })

  it('is asked for again after a minute when there was none', async () => {
    engine.call.mockResolvedValue({ version: null, data: null })
    await loadFoundProjectIcon(folders)
    vi.advanceTimersByTime(MINUTE - 1)
    await loadFoundProjectIcon(folders)
    expect(engine.call).toHaveBeenCalledTimes(1)
    vi.advanceTimersByTime(1)
    engine.call.mockResolvedValue({ version: 'v1', data: PNG })
    await loadFoundProjectIcon(folders)
    expect(foundProjectIcon(folders)).toBe(PNG)
  })

  it.each([
    ['none', { version: null, data: null }],
    ['no answer', null],
    ['markup', { version: 'v1', data: '<svg></svg>' }],
    ['an address', { version: 'v1', data: 'https://example.com/a.png' }],
    ['another type', { version: 'v1', data: 'data:text/html;base64,AAAA' }],
    ['more behind it', { version: 'v1', data: `${PNG}"><script>` }],
    // Never asked with a version, so it can't be the one there is.
    ['no bytes', { version: 'v1', data: null }],
  ])('has none for %s', async (_, answer) => {
    engine.call.mockResolvedValue(answer)
    await loadFoundProjectIcon(folders)
    expect(foundProjectIcon(folders)).toBeNull()
  })

  it('is one for each theme where the SVG knows both', async () => {
    const icon =
      '<svg><style>a{b:c}@media(prefers-color-scheme:dark){a{b:d}}</style></svg>'
    const data = `data:image/svg+xml;base64,${btoa(icon)}`
    engine.call.mockResolvedValue({ version: 'v1', data })
    await loadFoundProjectIcon(folders)
    const [light, dark] = [
      foundProjectIcon(folders),
      foundDarkProjectIcon(folders),
    ].map((url) => atob(url?.split(',')[1] ?? ''))
    expect(light).toBe('<svg><style>a{b:c}</style></svg>')
    expect(dark).toBe('<svg><style>a{b:c}a{b:d}</style></svg>')
  })

  it('keeps the one for a dark theme with it', async () => {
    engine.call.mockResolvedValue({ version: 'v1', data: PNG, dark: SVG })
    await loadFoundProjectIcon(folders)
    expect(foundDarkProjectIcon(folders)).toBe(SVG)

    vi.advanceTimersByTime(10 * MINUTE)
    engine.call.mockResolvedValue({ version: 'v1', data: null })
    await loadFoundProjectIcon(folders)
    expect(foundProjectIcon(folders)).toBe(PNG)
    expect(foundDarkProjectIcon(folders)).toBe(SVG)

    vi.advanceTimersByTime(10 * MINUTE)
    engine.call.mockResolvedValue({
      version: 'v2',
      data: PNG,
      dark: 'https://example.com/a.png',
    })
    await loadFoundProjectIcon(folders)
    expect(foundProjectIcon(folders)).toBe(PNG)
    expect(foundDarkProjectIcon(folders)).toBeNull()
  })

  it('asks again by itself after a failed call, and keeps what it has', async () => {
    await loadFoundProjectIcon(folders)
    vi.advanceTimersByTime(10 * MINUTE)
    engine.call.mockRejectedValueOnce(new Error('starting'))
    await loadFoundProjectIcon(folders)
    expect(foundProjectIcon(folders)).toBe(PNG)
    engine.call.mockResolvedValue({ version: 'v2', data: SVG })
    await vi.advanceTimersByTimeAsync(2_000)
    expect(foundProjectIcon(folders)).toBe(SVG)
  })

  it('stops asking once the worker is gone', async () => {
    engine.call.mockRejectedValue(new Error('gone'))
    await loadFoundProjectIcon(folders)
    setChatCapabilitiesForTests({ projectIcons: false })
    await vi.advanceTimersByTimeAsync(5 * MINUTE)
    expect(engine.call).toHaveBeenCalledTimes(1)
    // Nobody has looked, so it is asked when the worker is back.
    expect(foundProjectIcon(folders)).toBeUndefined()
    setChatCapabilitiesForTests({ projectIcons: true })
    engine.call.mockResolvedValue({ version: 'v1', data: PNG })
    await loadFoundProjectIcon(folders)
    expect(foundProjectIcon(folders)).toBe(PNG)
  })

  it('has none without a folder', async () => {
    await loadFoundProjectIcon([])
    expect(engine.call).not.toHaveBeenCalled()
  })
})
