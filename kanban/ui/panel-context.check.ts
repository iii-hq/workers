// Self-check for src/panel-context.ts: `node panel-context.check.ts` from kanban/ui (Node 24 strips types).
import assert from 'node:assert/strict'
import { contextTicket } from './src/panel-context.ts'

assert.equal(contextTicket({ ticket: 'abc' }), 'abc')
assert.equal(contextTicket({ ticket: ' abc ' }), 'abc')
assert.equal(contextTicket({ ticket: '' }), null)
assert.equal(contextTicket({ ticket: 3 }), null)
assert.equal(contextTicket({ id: 'abc' }), null, 'the ticket page context is not an open request')
assert.equal(contextTicket(null), null)
assert.equal(contextTicket('abc'), null)

console.log('panel-context.check: ok')
