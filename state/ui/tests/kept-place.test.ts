import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { parsePlace, placeThatExists } from '../src/page/kept-place.ts'

const nowhere = { scope: null, key: null }
const place = { scope: 'orders', key: 'o-1' }

describe('the place the State page comes back to', () => {
  it('is the scope and the key it was left at', () => {
    assert.deepEqual(parsePlace(JSON.parse(JSON.stringify(place))), place)
    assert.deepEqual(parsePlace({ scope: 'orders', key: null }), { scope: 'orders', key: null })
  })

  it('is the start for anything it cannot use', () => {
    for (const kept of [null, 'orders', 3, [], {}, { scope: '', key: 'o-1' }, { scope: 7 }, { key: 'o-1' }])
      assert.deepEqual(parsePlace(kept), nowhere)
    assert.deepEqual(parsePlace({ scope: 'orders', key: 7 }), { scope: 'orders', key: null })
  })

  it('stays while the lists are on their way', () => {
    assert.equal(placeThatExists(place, null, null), place)
    assert.equal(placeThatExists(place, ['orders'], null), place)
    assert.equal(placeThatExists(place, ['orders'], ['o-1']), place)
  })

  it('goes back as far as something is gone', () => {
    assert.deepEqual(placeThatExists(place, ['orders'], ['o-2']), { scope: 'orders', key: null })
    assert.deepEqual(placeThatExists(place, ['customers'], ['o-1']), nowhere)
  })
})
