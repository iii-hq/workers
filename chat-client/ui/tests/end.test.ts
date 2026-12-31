import { expect, it } from 'vitest'
import { type Stands, standsAt } from '../src/end'

const list = (scrollTop: number, clientHeight = 500, scrollHeight = 1000) => ({ scrollHeight, scrollTop, clientHeight })
const at = (stick: boolean, top: number): Stands => ({ stick, top, room: 500, height: 1000 })

it('a list at its end goes back there when the field under it grew', () => {
  // Four lines more in the field: 84 are missing at the end, and nobody scrolled.
  expect(standsAt(list(500, 416), at(true, 500))).toMatchObject({ stick: true, room: 416, back: true })
  // It was somewhere else before: there it stays.
  expect(standsAt(list(200, 416), at(false, 200))).toMatchObject({ stick: false, room: 416, back: false })
})

it('and when what is in it grew', () => {
  expect(standsAt(list(500, 500, 1090), at(true, 500))).toMatchObject({ stick: true, back: true })
  // The person went up in the same moment.
  expect(standsAt(list(300, 500, 1090), at(true, 500))).toMatchObject({ stick: false, back: false })
})

it('a list that is scrolled is where the person put it', () => {
  expect(standsAt(list(400), at(true, 500))).toMatchObject({ stick: false, back: false })
  expect(standsAt(list(450), at(false, 300))).toMatchObject({ stick: true, back: false })
})
