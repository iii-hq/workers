import { expect, it } from 'vitest'
import { gotNoAnswer, problemOf } from './failure'

it('reads the code a message begins with, also behind the engine’s own words', () => {
  expect(
    problemOf(new Error('invocation_failed: head_moved: Somebody pushed.')),
  ).toEqual({ code: 'head_moved', message: 'Somebody pushed.' })
})

it('knows a text that somebody else has changed for a refusal', () => {
  const refused = new Error('invocation_failed: changed: Nothing was written.')
  expect(problemOf(refused).code).toBe('changed')
  expect(gotNoAnswer(refused)).toBe(false)
  const twice = { code: 'changed', message: 'changed: Nothing was written.' }
  expect(problemOf(twice)).toEqual({
    code: 'changed',
    message: 'Nothing was written.',
  })
  expect(gotNoAnswer(twice)).toBe(false)
  // The same word in a sentence is no code.
  const said = 'The connection has changed: try again.'
  expect(problemOf(new Error(said)).message).toBe(said)
})

it('says what a click alone may not do in the worker’s words, as a refusal', () => {
  const error = new Error(
    'needs_approval: It names a bot. Nothing was changed.',
  )
  expect(problemOf(error)).toEqual({
    code: 'needs_approval',
    message: 'It names a bot. Nothing was changed.',
  })
  expect(gotNoAnswer(error)).toBe(false)
})

it('takes no code out of the middle of a sentence', () => {
  const message = 'The branch was not_found in this list'
  expect(problemOf(new Error(message))).toEqual({
    code: 'unavailable',
    message,
  })
})

it('tells a call without an answer from a refused one', () => {
  expect(problemOf(new Error('Call timed out after 30000 ms')).code).toBe(
    'timeout',
  )
})

it('takes a refusal with a code it doesn’t know for a refusal', () => {
  const refused = Object.assign(new Error('Not mergeable.'), {
    code: 'not_mergeable',
  })
  expect(gotNoAnswer(refused)).toBe(false)
  expect(gotNoAnswer(new Error('The connection closed.'))).toBe(true)
  const late = Object.assign(new Error('Too long.'), { code: 'TIMEOUT' })
  expect(gotNoAnswer(late)).toBe(true)
  // The worker went away in the middle of it.
  const stopped = { code: 'invocation_stopped', message: 'Invocation stopped' }
  expect(gotNoAnswer(stopped)).toBe(true)
  const cut = { code: 'invocation_error', message: 'result channel closed' }
  expect(gotNoAnswer(cut)).toBe(true)
  const gone = { code: 'function_not_found', message: 'No such function.' }
  expect(gotNoAnswer(gone)).toBe(false)
})

it('believes the worker when it says that nobody knows', () => {
  const failed = (message: string) =>
    gotNoAnswer(
      Object.assign(new Error(message), { code: 'invocation_failed' }),
    )
  expect(failed('unavailable: It may have happened or not.')).toBe(true)
  expect(failed('invocation_failed: unavailable: EOF')).toBe(true)
  expect(failed('timeout: No answer in 30 s.')).toBe(true)
  expect(failed('offline: No connection to the service.')).toBe(false)
  expect(failed('offline: dial tcp: i/o timeout')).toBe(false)
  // Another code whose words speak of it.
  expect(failed('unavailable: the runner is offline: 502')).toBe(true)
  // Its code can be all that is left of it.
  expect(gotNoAnswer(new Error('merge_unknown: Try again.'))).toBe(false)
  expect(gotNoAnswer(new Error('offline: No connection.'))).toBe(false)
  expect(failed('github::pr::comment: gh exited 1: no')).toBe(false)
})

it('takes the code an error has as a field', () => {
  const error = Object.assign(new Error('Somebody pushed.'), {
    code: 'head_moved',
  })
  expect(problemOf(error).code).toBe('head_moved')
})

/** As a worker's failure comes that puts all of it into the message. */
const packed = (body: object) => ({
  code: 'invocation_failed',
  message: `invocation_failed: ${JSON.stringify({ origin: 'x', ...body, trace: 'ab' })}`,
})

it('reads a failure that comes as JSON in the message', () => {
  const sign_in_url = 'https://iii.example/connect'
  const said = '#12 has a newer commit.\nRead it again.'
  expect(
    problemOf(packed({ failure: { _tag: 'F', code: 'head_moved', said } })),
  ).toEqual({ code: 'head_moved', message: said })
  const signedOut = { code: 'not_signed_in', said: 'Sign in.', sign_in_url }
  expect(problemOf(packed({ failure: signedOut }))).toEqual({
    code: 'not_signed_in',
    message: 'Sign in.',
    sign_in_url,
  })
  // Its words beside it, with the code in front.
  expect(
    problemOf(
      packed({ failure: { _tag: 'F' }, message: 'forbidden: Not yours.' }),
    ),
  ).toEqual({ code: 'forbidden', message: 'Not yours.' })
  // Why, but not whether anything was done.
  const why = 'The service answered HTTP 403: Not yours.'
  const unclear = { code: 'unclear', message: why }
  expect(problemOf(packed({ failure: { _tag: 'F' }, message: why }))).toEqual(
    unclear,
  )
  // Kept, and read again later.
  expect(problemOf(unclear)).toEqual(unclear)
  // Nothing to be read: never the JSON itself.
  expect(problemOf(packed({ failure: { _tag: 'F', status: 409 } }))).toEqual({
    code: 'unavailable',
    message: 'Its worker failed and didn’t say how.',
  })
  const words = 'The file {a} is gone.'
  expect(problemOf(new Error(words)).message).toBe(words)
})

it('takes a write for refused only when its worker says so', () => {
  const failed = (body: object) => gotNoAnswer(packed(body))
  expect(failed({ failure: { code: 'forbidden', said: 'No.' } })).toBe(false)
  expect(failed({ error: { code: 'denied', message: 'No.' } })).toBe(false)
  expect(failed({ failure: { code: 'unavailable', said: 'Gone.' } })).toBe(true)
  expect(failed({ error: { code: 'interrupted', message: 'Stop.' } })).toBe(
    true,
  )
  // Nobody knows: it is looked at before anybody repeats it.
  expect(failed({ failure: { _tag: 'F' }, message: 'HTTP 502.' })).toBe(true)
  expect(gotNoAnswer({ code: 'unclear', message: 'HTTP 502.' })).toBe(true)
  expect(failed({ failure: { _tag: 'F', status: 409 } })).toBe(true)
})

it('reads what stands in or around such JSON', () => {
  const said = (message: string) =>
    problemOf({ code: 'invocation_failed', message })
  const status = 'HTTP 502: {"message":"Bad gateway."}'
  // Behind the engine's or a function's own words.
  const failure = { failure: { code: 'head_moved', said: 'Look again.' } }
  for (const front of ['handler error: ', 'service::comment: '])
    expect(said(front + JSON.stringify(failure))).toEqual({
      code: 'head_moved',
      message: 'Look again.',
    })
  // The code in front of a service's answer isn't lost with it.
  expect(said(`unavailable: ${status}`)).toEqual({
    code: 'unavailable',
    message: 'HTTP 502: Bad gateway.',
  })
  expect(
    said(JSON.stringify({ failure: {}, message: `forbidden: ${status}` })),
  ).toEqual({ code: 'forbidden', message: 'HTTP 502: Bad gateway.' })
  expect(said('{"error":"Not yours."}').message).toBe('Not yours.')
  expect(problemOf(new Error('{"message":"Not yours."}')).message).toBe(
    'Not yours.',
  )
  expect(said('It answered: {"a":1}').message).toBe('It answered')
  // What was done stands in front of what the service said.
  const half = 'The comment is there, closing it failed'
  expect(said(`half_done: ${half}: {"message":"Not valid."}`)).toEqual({
    code: 'half_done',
    message: `${half}: Not valid.`,
  })
  expect(
    problemOf({ code: 'half_done', message: 'It failed: invalid: No label.' }),
  ).toEqual({ code: 'half_done', message: 'It failed: invalid: No label.' })
})

it('takes no time-out from a sentence with a code of its own', () => {
  const said = 'The check timeout-test failed.'
  const failure = { code: 'not_mergeable', said }
  expect(problemOf(packed({ failure })).code).toBe('unavailable')
  expect(gotNoAnswer(packed({ failure }))).toBe(false)
})

it('never takes a write that was cut off for refused', () => {
  const failed = (message: string) =>
    gotNoAnswer({ code: 'invocation_failed', message })
  expect(failed('unavailable: HTTP 502: {"message":"Bad gateway."}')).toBe(true)
  expect(failed('interrupted: The worker stops.')).toBe(true)
  expect(
    failed('handler error: {"failure":{"code":"unavailable","said":"Gone."}}'),
  ).toBe(true)
  expect(failed('service::comment: interrupted: The worker stops.')).toBe(true)
  expect(failed('{"failure":"It broke."}')).toBe(true)
  // The one around it knows that nobody heard an answer.
  const around = 'HTTP 422: {"code":"bad_gateway","message":"No."}'
  for (const code of ['unavailable', 'TIMEOUT', 'invocation_stopped'])
    expect(gotNoAnswer({ code, message: around })).toBe(true)
  for (const code of ['ETIMEDOUT', 'gateway_timeout', 'ECONNRESET'])
    expect(gotNoAnswer(packed({ failure: { code, said: 'No.' } }))).toBe(true)
  const last = 'Last step: not_found: x'
  expect(gotNoAnswer({ code: 'interrupted', message: last })).toBe(true)
  // The function broke in the middle of it, or says no code at all.
  const broke = { code: 'invocation_failed', message: 'x is undefined' }
  expect(gotNoAnswer(packed({ error: broke }))).toBe(true)
  expect(gotNoAnswer(packed({ failure: { code: '', said: 'No.' } }))).toBe(true)
})
