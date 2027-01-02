import { expect, it, vi } from 'vitest'
import { isOperatorConfiguration } from '@/pages/Configuration/lib/configuration-catalog'
import * as api from '@/pages/Configuration/tabs/WorkersTab/api'
import {
  isPartConfiguration,
  loadPartChoice,
  partEntries,
  readPartChoice,
  storePartChoice,
} from './part-entries'

const id = partEntries.modelPicker
const ours = { id, metadata: { iii_console: 'part' } }

it("reads the console's own looks and a worker's, and nothing else", () => {
  expect(readPartChoice('ade:t3')).toBe('ade:t3')
  expect(readPartChoice('chat-lists/focus')).toBe('chat-lists/focus')
  for (const value of [null, 1, '', 'iii', 'ade:', 'a/b/c', 'a b/c', 'a/B'])
    expect(readPartChoice(value)).toBeNull()
  expect(readPartChoice(`w/${'a'.repeat(200)}`)).toBeNull()
})

it("keeps its entries out of the workers' settings", () => {
  expect(isPartConfiguration(ours)).toBe(true)
  expect(isOperatorConfiguration(ours)).toBe(false)
  expect(isOperatorConfiguration({ id, metadata: null })).toBe(true)
})

it("leaves another worker's entry of the same name alone", async () => {
  const schema = vi.spyOn(api, 'getConfigurationSchema')
  const set = vi.spyOn(api, 'setConfiguration')
  schema.mockResolvedValue({ id, metadata: {} } as never)
  await expect(loadPartChoice(id)).rejects.toThrow('another worker')
  await expect(storePartChoice(id, 'ade:t3')).rejects.toThrow('another worker')
  expect(set).not.toHaveBeenCalled()
  schema.mockResolvedValue(ours as never)
  set.mockResolvedValue({} as never)
  vi.spyOn(api, 'getConfiguration').mockResolvedValue(null)
  expect(await loadPartChoice(id)).toBeNull()
  await storePartChoice(id, 'ade:t3')
  expect(set).toHaveBeenCalledWith({ id, value: 'ade:t3' })
})

it("keeps only the console's hidden models out of Workers", () => {
  const id = partEntries.hiddenModels
  expect(
    isOperatorConfiguration({ id, metadata: { iii_console: 'hidden-models' } }),
  ).toBe(false)
  expect(
    isOperatorConfiguration({ id, metadata: { iii_console: 'part' } }),
  ).toBe(true)
  expect(
    isOperatorConfiguration({
      ...ours,
      metadata: { iii_console: 'hidden-models' },
    }),
  ).toBe(true)
})

it("keeps only the console's effort display out of Workers", () => {
  const id = partEntries.effortDisplay
  expect(
    isOperatorConfiguration({
      id,
      metadata: { iii_console: 'effort-display' },
    }),
  ).toBe(false)
  expect(
    isOperatorConfiguration({ id, metadata: { iii_console: 'part' } }),
  ).toBe(true)
  expect(
    isOperatorConfiguration({
      ...ours,
      metadata: { iii_console: 'effort-display' },
    }),
  ).toBe(true)
})
