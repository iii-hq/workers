// A refusal whose answer went to a lost connection outlives its page, which the console opens anew after a break. It
// belongs to the screen it was pressed on.
import { act } from 'react'
import { expect, it } from 'vitest'
import { type Launch, leaveRefusal, returnToRefusal, setLaunch, useLaunch } from '../asked'
import { root, usePage } from './util'

usePage()

let launch: Launch = null
const Shown = () => {
  launch = useLaunch()
  return null
}
const error = { code: 'TIMEOUT', message: 'It may have arrived.' }

it.each([
  ['stays on the screen it was pressed on', 'overview', 'refused'],
  ['goes on another one', 'secrets', undefined],
])('a refusal that outlives its page %s', async (_, opened, kind) => {
  await act(async () => root.render(<Shown />))
  await act(async () => setLaunch({ kind: 'refused', error, lost: true }))
  await act(async () => leaveRefusal('overview'))
  // A page that closes before it knows its screen forgets nothing.
  await act(async () => leaveRefusal(null))
  expect(launch?.kind).toBe('refused')
  await act(async () => returnToRefusal(opened))
  expect(launch?.kind).toBe(kind)
  await act(async () => setLaunch(null))
})
