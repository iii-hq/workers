import assert from 'node:assert/strict'
import { test } from 'node:test'
import { explainError } from './explain-error.ts'

test('the Screen Recording preflight reads as a headline, a next step and a settings link', () => {
  const out = explainError(
    'Screen Recording is not granted to this worker, so a screenshot would capture only the desktop wallpaper (every window stripped). macOS has been asked for it.',
  )
  assert.equal(out.headline, 'Screen Recording is off for this worker')
  assert.match(out.detail ?? '', /screen_capture_preflight/)
  assert.match(out.settingsUrl ?? '', /Privacy_ScreenCapture/)
})

test('a long unknown error leads with its first sentence', () => {
  const out = explainError('The guest executor did not answer. It may be down or behind a firewall.')
  assert.equal(out.headline, 'The guest executor did not answer.')
  assert.equal(out.detail, 'It may be down or behind a firewall.')
})

test('a short error stays as it is', () => {
  assert.deepEqual(explainError('connection refused'), { headline: 'connection refused' })
})

test('a refused connection names the address and the next step', () => {
  const out = explainError('failed to connect to ws://127.0.0.1:9/ws: IO error: Connection refused (os error 61)')
  assert.equal(out.headline, "Couldn't reach ws://127.0.0.1:9")
  assert.match(out.detail ?? '', /guest executor is running/)
})

test('a click while somebody has the wheel says who has it, not what an agent does about it', () => {
  const out = explainError(
    'a person has the wheel of this computer; wait until `hold` is gone from computer::sessions::list, then read the screen again: they may have changed it',
  )
  assert.equal(out.headline, 'Somebody has the wheel of this computer')
  assert.doesNotMatch(out.detail ?? '', /computer::/)
})
