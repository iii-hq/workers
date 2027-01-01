// @vitest-environment jsdom
import { beforeEach, expect, it, vi } from 'vitest'
import { isOperatorConfiguration } from '@/pages/Configuration/lib/configuration-catalog'
import type { ChoiceValue } from '../kept-choice'
import {
  isPersonalConfiguration,
  personalSetting,
  personalSettings,
  readListed,
  settingsInUse,
} from './personal-setting'

type Contrast = 'system' | 'softer' | 'standard' | 'more'
const contrast = (keptBefore?: () => unknown) =>
  personalSetting<Contrast>('console-contrast', keptBefore)
const opacity = () => personalSetting<number>('console-menu-opacity')

beforeEach(() => localStorage.clear())

it('lists every setting once, with a default it can have', () => {
  const ids = personalSettings.map(({ id }) => id)
  expect(new Set(ids).size).toBe(ids.length)
  for (const one of personalSettings) {
    expect(one.id).toMatch(/^console-[a-z-]+$/)
    expect(readListed(one, one.default), one.id).toBe(one.default)
    expect(readListed(one, null), one.id).toBeNull()
  }
})

it('counts at once here, and goes up to the engine', async () => {
  const setting = contrast()
  const save = vi.fn(async (_: ChoiceValue | null) => undefined)
  setting.storeWith(save)
  setting.receive(null)
  expect([setting.read(), setting.chosen()]).toEqual(['system', null])
  setting.write('more')
  expect(setting.read()).toBe('more')
  // The next visit, before the engine has answered.
  expect(contrast().read()).toBe('more')
  await vi.waitFor(() => expect(save.mock.calls).toEqual([['more']]))
  setting.write(null)
  expect(setting.read()).toBe('system')
  await vi.waitFor(() => expect(save.mock.calls).toEqual([['more'], [null]]))
})

it('follows what another browser chose, and tells whoever draws it', () => {
  const setting = opacity()
  const heard = vi.fn()
  const off = setting.subscribe(heard)
  setting.receive(60)
  expect(setting.read()).toBe(60)
  expect(heard).toHaveBeenCalledTimes(1)
  setting.receive(60)
  expect(heard).toHaveBeenCalledTimes(1)
  off()
})

it("takes what the list doesn't have for nothing chosen", () => {
  const setting = opacity()
  for (const value of [39, 101, 60.5, '60', true, {}, 'url(//x)']) {
    setting.receive(value)
    expect(setting.read(), String(value)).toBe(100)
    setting.write(value as number)
    expect(setting.chosen(), String(value)).toBeNull()
  }
})

it('gives the engine what this browser had before, if it has none', async () => {
  const setting = contrast(() => 'softer')
  expect(setting.read()).toBe('softer')
  const save = vi.fn(async (_: ChoiceValue | null) => undefined)
  setting.storeWith(save)
  setting.receive(null)
  await vi.waitFor(() => expect(save.mock.calls).toEqual([['softer']]))
  // A later browser follows what is there.
  localStorage.clear()
  const later = contrast(() => 'standard')
  later.storeWith(save)
  later.receive('softer')
  expect(later.read()).toBe('softer')
  expect(save).toHaveBeenCalledTimes(1)
})

it('keeps an older choice, though its old place is written without it', () => {
  let older: string | null = 'softer'
  const setting = contrast(() => older)
  older = null
  expect(setting.read()).toBe('softer')
})

it('says once what this browser had, where another device had chosen', async () => {
  const save = vi.fn(async (_: ChoiceValue | null) => undefined)
  const meet = (own: string, engine: string | null) => {
    localStorage.clear()
    const setting = contrast(() => own)
    setting.storeWith(save)
    setting.receive(engine)
    return setting as typeof setting & {
      difference(): { had: string; now: string } | null
      settle(everywhere: boolean): void
    }
  }
  // The same on both, or nothing there yet: nothing to ask.
  expect(meet('more', 'more').difference()).toBeNull()
  expect(meet('more', null).difference()).toBeNull()

  const asked = meet('more', 'softer')
  expect(asked.read()).toBe('softer')
  expect(asked.difference()).toMatchObject({ had: 'More', now: 'Softer' })
  // Still there after a reload, and gone when another choice comes.
  expect((contrast() as typeof asked).difference()?.had).toBe('More')
  asked.receive('standard')
  expect(asked.difference()).toBeNull()
  asked.receive('softer')
  expect(asked.difference()).toBeNull()

  const no = meet('more', 'softer')
  save.mockClear()
  no.settle(false)
  expect([no.read(), no.difference()]).toEqual(['softer', null])
  expect(save).not.toHaveBeenCalled()

  const yes = meet('more', 'softer')
  yes.settle(true)
  expect([yes.read(), yes.difference()]).toEqual(['more', null])
  await vi.waitFor(() => expect(save).toHaveBeenCalledWith('more'))
})

it("keeps its entries out of the workers' settings, and only its own", () => {
  const id = 'console-contrast'
  const ours = { id, metadata: { iii_console: 'personal' } }
  expect(isPersonalConfiguration(ours)).toBe(true)
  expect(isOperatorConfiguration(ours)).toBe(false)
  expect(isPersonalConfiguration({ ...ours, id: 'other' })).toBe(false)
  expect(isOperatorConfiguration({ id, metadata: null })).toBe(true)
})

it('refuses a setting that is not in the list', () => {
  const before = settingsInUse().length
  expect(() => personalSetting('console-nothing')).toThrow('settings.json')
  expect(settingsInUse()).toHaveLength(before)
})
