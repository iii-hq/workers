import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const open = vi.hoisted(() => vi.fn())
vi.mock('@/pages/Configuration/lib/reveal-general-row', () => ({
  openGeneralSettingsRow: open,
}))

import {
  GENERAL_ANCHOR,
  generalSearchFields,
} from '@/pages/Configuration/lib/general-settings-index'
import { settingEntries } from './settings'
import { filterEntries, type PaletteEntry, parseQuery } from './sources'

beforeEach(() => open.mockReset())
afterEach(() => vi.restoreAllMocks())

const find = (text: string, approvalGate = true) =>
  filterEntries(
    settingEntries(generalSearchFields(approvalGate, { projects: true })),
    text,
    parseQuery(text, 'all').kinds,
  ).map((entry) => entry.title)

describe('settings in the palette', () => {
  it('are found by name, by section and by the words people use', () => {
    expect(find('interface theme')[0]).toBe('Interface theme')
    expect(find('clock')).toContain('Time format')
    expect(find('dark')).toContain('Interface theme')
  })

  it('stay out of the empty palette, which opens pages and chats', () => {
    expect(find('')).toEqual([])
  })

  it('are only those this engine shows', () => {
    expect(find('permission mode')).toContain('Default permission mode')
    expect(find('permission mode', false)).not.toContain(
      'Default permission mode',
    )
  })

  it('lead to their row, or to its section while the row is hidden', () => {
    const entries = settingEntries(generalSearchFields(true))
    entries.find((entry) => entry.title === 'Interface theme')?.run()
    expect(open).toHaveBeenLastCalledWith([GENERAL_ANCHOR.theme])
    entries.find((entry) => entry.id === 'setting:allowlist')?.run()
    expect(open.mock.lastCall?.[0]).toHaveLength(2)
  })

  it('are rows, not the headings above them', () => {
    expect(find('providers')).not.toContain('Providers')
    expect(find('setup')).not.toContain('Setup')
    expect(find('appearance')).toContain('Interface theme')
  })

  it('stay below an action that is found by the same word', () => {
    const action: PaletteEntry = {
      id: 'action:tab',
      kind: 'action',
      title: 'New workspace',
      keywords: ['tab'],
      run: () => {},
    }
    const found = filterEntries(
      [...settingEntries(generalSearchFields(true)), action],
      'tab',
      parseQuery('tab', 'all').kinds,
    ).map((entry) => entry.title)
    expect(found[0]).toBe('New workspace')
    expect(found).toContain('Tab limit')
  })

  it('have one id each', () => {
    const ids = settingEntries(
      generalSearchFields(true, {
        projects: true,
        descriptions: true,
        claudeAccounts: true,
        skipPermissions: true,
        autocompact: true,
        harnesses: true,
      }),
    ).map((entry) => entry.id)
    expect(new Set(ids).size).toBe(ids.length)
  })
})
