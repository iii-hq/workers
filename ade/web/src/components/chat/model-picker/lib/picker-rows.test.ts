import { describe, expect, it } from 'vitest'
import { type ModelPickerItem, tallestTabUnits } from './picker-rows'

const model = (slug: string, more: Partial<ModelPickerItem> = {}) =>
  ({ instanceId: 'iii', slug, name: slug, ...more }) as ModelPickerItem

describe('the height of the tallest tab', () => {
  const height = (
    models: ModelPickerItem[],
    headings = new Map<string, { name: string }[]>(),
  ) => tallestTabUnits(models, new Set(), headings)

  it('counts a row that names its provider as the higher one it is', () => {
    expect(height([])).toBe(0)
    expect(height([model('a')])).toBe(8)
    expect(height([model('a', { subProvider: 'Acme' })])).toBe(11)
    expect(height([model('a', { subProvider: 'Acme' }), model('b')])).toBe(19.5)
  })

  it('counts it as a low one under a heading that names the provider', () => {
    const headings = new Map([['iii', [{ name: 'Acme' }]]])
    expect(height([model('a', { subProvider: 'Acme' })], headings)).toBe(16.5)
  })
})
