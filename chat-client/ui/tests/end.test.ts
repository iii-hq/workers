import { expect, it } from 'vitest'
import { standsAt } from '../src/end'

const list = (scrollTop: number, clientHeight: number) => ({ scrollHeight: 1000, scrollTop, clientHeight })

it('a list at its end goes back there when the field under it grew', () => {
  // Four lines more in the field: 84 are missing at the end, and nobody scrolled.
  expect(standsAt(list(500, 416), { stick: true, room: 500 })).toEqual({ stick: true, room: 416, back: true })
  // It was somewhere else before: there it stays.
  expect(standsAt(list(200, 416), { stick: false, room: 500 })).toEqual({ stick: false, room: 416, back: false })
})

it('a list that is scrolled is where the person put it', () => {
  expect(standsAt(list(400, 500), { stick: true, room: 500 })).toEqual({ stick: false, room: 500, back: false })
  expect(standsAt(list(450, 500), { stick: false, room: 500 }).stick).toBe(true)
})
