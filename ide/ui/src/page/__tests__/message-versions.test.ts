import { describe, expect, it } from 'vitest'
import { NO_MESSAGE, stepBack, typed, written } from '../message-versions'

describe('the versions of a commit message', () => {
  it('step back through every written one to what the person typed', () => {
    let box = typed(NO_MESSAGE, 'my words')
    for (const text of ['one', 'two', 'three']) box = written(box, text)
    const seen: string[] = []
    while (box.earlier.length > 0) {
      box = stepBack(box)
      seen.push(box.text)
    }
    expect(seen).toEqual(['two', 'one', 'my words'])
    expect(box.own).toBe(true)
  })

  it('end at the first written one when nothing was typed', () => {
    const box = stepBack(written(written(NO_MESSAGE, 'one'), 'two'))
    expect(box).toEqual({ text: 'one', own: false, earlier: [] })
  })

  it('keep no step for the same text again', () => {
    expect(written(written(NO_MESSAGE, 'one'), 'one').earlier).toEqual([])
  })

  // Prevents: the own text is lost, because a model once wrote the same.
  it('stay the person’s own when the same words are written', () => {
    const box = written(written(typed(NO_MESSAGE, 'my words'), 'my words'), 'one')
    expect(stepBack(typed(box, 'one, edited')).text).toBe('my words')
  })

  it('end with typing, which keeps both the edited text and the draft before', () => {
    let box = written(written(typed(NO_MESSAGE, 'my words'), 'one'), 'two')
    box = typed(box, 'two, edited')
    expect(box.earlier.map((version) => version.text)).toEqual(['my words'])

    box = stepBack(box)
    expect(box.text).toBe('my words')
    box = stepBack(box)
    expect(box.text).toBe('two, edited')
  })

  it('go back over an edited text to the draft before it, in a new run', () => {
    let box = typed(written(typed(NO_MESSAGE, 'my words'), 'one'), 'one, edited')
    box = stepBack(written(box, 'two'))
    expect(box.text).toBe('one, edited')
    expect(stepBack(box).text).toBe('my words')
  })
})
