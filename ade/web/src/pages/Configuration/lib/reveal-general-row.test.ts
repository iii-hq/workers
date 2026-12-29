// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest'
import { GENERAL_LOADING, openGeneralSettingsRow } from './reveal-general-row'

describe('openGeneralSettingsRow', () => {
  afterEach(() => {
    document.body.innerHTML = ''
    window.location.hash = ''
    vi.restoreAllMocks()
  })

  it('opens the General settings tab and scrolls to the first anchor that exists', () => {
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
    expect(scroll).toHaveBeenCalledWith(
      expect.objectContaining({ block: 'center' }),
    )
    expect(row.hasAttribute('data-search-flash')).toBe(true)
  })

  it('waits for a row whose page is still loading, but not for ever', () => {
    vi.useFakeTimers()
    const appear = (id: string) => {
      const row = document.createElement('div')
      row.id = id
      row.scrollIntoView = vi.fn()
      document.body.append(row)
      vi.advanceTimersByTime(100)
      return row.scrollIntoView
    }
    openGeneralSettingsRow(['slow-row'])
    vi.advanceTimersByTime(3_000)
    expect(appear('slow-row')).toHaveBeenCalled()

    openGeneralSettingsRow(['first-row'])
    openGeneralSettingsRow(['second-row'])
    expect(appear('first-row')).not.toHaveBeenCalled()
    expect(appear('second-row')).toHaveBeenCalled()

    openGeneralSettingsRow(['late-row'])
    vi.advanceTimersByTime(10_000)
    expect(appear('late-row')).not.toHaveBeenCalled()

    // The time runs only once the settings are there.
    const loading = document.createElement('div')
    loading.id = GENERAL_LOADING
    document.body.append(loading)
    openGeneralSettingsRow(['patient-row'])
    vi.advanceTimersByTime(10_000)
    loading.remove()
    expect(appear('patient-row')).toHaveBeenCalled()
    openGeneralSettingsRow(['never-row'])
    vi.advanceTimersByTime(10_000)
    expect(appear('never-row')).not.toHaveBeenCalled()
    vi.useRealTimers()
  })
})
