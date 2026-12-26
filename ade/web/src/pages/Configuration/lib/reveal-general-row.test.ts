// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest'
import { openGeneralSettingsRow } from './reveal-general-row'

const settings = vi.hoisted(() => ({ preload: vi.fn(async () => {}) }))
vi.mock('@/lib/screen-code', () => ({ settingsCode: settings }))

describe('openGeneralSettingsRow', () => {
  afterEach(() => {
    document.body.innerHTML = ''
    window.location.hash = ''
    vi.restoreAllMocks()
  })

  it('opens the General settings tab and scrolls to the first anchor that exists', async () => {
    const row = document.createElement('div')
    row.id = 'settings-general-allowlist'
    document.body.append(row)
    const scroll = vi.fn()
    row.scrollIntoView = scroll
    vi.spyOn(window, 'requestAnimationFrame').mockImplementation((cb) => {
      cb(0)
      return 0
    })

    openGeneralSettingsRow(['missing-row', 'settings-general-allowlist'])

    expect(window.location.hash).toBe('#/configuration')
    await vi.waitFor(() =>
      expect(scroll).toHaveBeenCalledWith(
        expect.objectContaining({ block: 'center' }),
      ),
    )
    expect(row.hasAttribute('data-search-flash')).toBe(true)
  })

  it('still finds the row when the code of Settings takes long', async () => {
    let arrive = () => {}
    settings.preload.mockReturnValueOnce(
      new Promise((resolve) => {
        arrive = resolve
      }),
    )
    const frames: FrameRequestCallback[] = []
    vi.spyOn(window, 'requestAnimationFrame').mockImplementation((cb) =>
      frames.push(cb),
    )
    const pass = (count: number) => {
      for (let i = 0; i < count; i += 1) frames.shift()?.(0)
    }

    openGeneralSettingsRow(['settings-general-allowlist'])
    pass(200)
    const row = document.createElement('div')
    row.id = 'settings-general-allowlist'
    row.scrollIntoView = vi.fn()
    document.body.append(row)
    arrive()
    await vi.waitFor(() => expect(frames).toHaveLength(1))
    pass(1)

    expect(row.scrollIntoView).toHaveBeenCalled()
  })
})
