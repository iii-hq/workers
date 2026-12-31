import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { readItemAddress } from './item-address'

// The harness runs these cases too: both must read an address the same way.
const cases = JSON.parse(
  readFileSync(
    new URL(
      '../../../../harness/tests/golden/item-addresses.json',
      import.meta.url,
    ),
    'utf8',
  ),
) as {
  items: { address: string; kind: string; page: string }[]
  none: string[]
}

describe('the address of a pull request or an issue', () => {
  it.each(cases.items)('$address is a $kind', ({ address, kind, page }) => {
    expect(readItemAddress(address)).toEqual({ kind, page })
    expect(readItemAddress(page)?.page).toBe(page)
  })

  it.each(cases.none)('%s is none', (address) => {
    expect(readItemAddress(address)).toBeNull()
  })
})
