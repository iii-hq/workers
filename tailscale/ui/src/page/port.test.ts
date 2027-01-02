import assert from 'node:assert/strict'
import { it } from 'node:test'
import { namesPort, shownPort } from './port.ts'

it('shows the default port as it is now until something is typed', () => {
  assert.equal(shownPort(null, 443), '443')
  assert.equal(shownPort(null, 8443), '8443')
  assert.equal(shownPort('443', 8443), '443')
  assert.equal(shownPort('', 443), '')
})

it('neither shows nor sends 0 for a worker without a default port', () => {
  assert.equal(shownPort(null, 0), '')
  assert.equal(shownPort(null, undefined), '')
  assert.equal(namesPort(''), false)
  assert.equal(namesPort('0'), false)
  assert.equal(namesPort('8443'), true)
})
