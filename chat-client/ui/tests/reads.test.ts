import { describe, expect, test } from 'vitest'
import { inTheList, touches } from '../src/api'
import { lastWins, oneAtATime } from '../src/reads'

const soon = () => new Promise((done) => setTimeout(done))

describe('reading again', () => {
  test('asked often while it runs, it runs once more, and all wait for that', async () => {
    let ends: () => void = () => {}
    let reads = 0
    const read = oneAtATime(() => {
      reads += 1
      return new Promise<void>((done) => {
        ends = done
      })
    })
    let done = 0
    for (let n = 0; n < 5; n++) void read().then(() => (done += 1))
    expect(reads).toBe(1)
    ends()
    await soon()
    expect([reads, done]).toEqual([2, 0])
    ends()
    await soon()
    expect([reads, done]).toEqual([2, 5])
    void read()
    expect(reads).toBe(3)
  })

  test('one that failed does not stand in the way of the next', async () => {
    let reads = 0
    const read = oneAtATime(async () => {
      reads += 1
      if (reads === 1) throw new Error('no')
    })
    await expect(read()).rejects.toThrow('no')
    await read()
    expect(reads).toBe(2)
  })

  test('what was asked first does not count after what was asked last', async () => {
    const answers: ((value: string) => void)[] = []
    const read = lastWins(() => new Promise<string>((done) => answers.push(done)))
    const both = [read(), read()]
    answers[1]('new')
    answers[0]('old')
    expect(await Promise.all(both)).toEqual([null, 'new'])
    const next = read()
    answers[2]('newest')
    expect(await next).toBe('newest')
  })
})

describe('what a person keeps for themselves', () => {
  test('only some of it changes the list, and without keys it may be all of it', () => {
    for (const key of ['star:c', 'section:1', 'level:c', 'draft:c:m', 'remind:1', 'activity_seen', 'prefs'])
      expect(inTheList([key])).toBe(true)
    expect(inTheList(['saved:m', 'later:m'])).toBe(false)
    expect(inTheList([])).toBe(true)
    expect(touches(['saved:m'], 'later:', 'saved:')).toBe(true)
    expect(touches(['prefs'], 'saved:')).toBe(false)
  })
})
