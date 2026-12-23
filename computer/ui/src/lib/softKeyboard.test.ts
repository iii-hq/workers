// Run: node --test src/lib/softKeyboard.test.ts (Node >= 23.6 strips types).
import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { diffTyped, TYPING_SENTINEL, typedEdits } from './softKeyboard.ts'

const S = TYPING_SENTINEL

describe('diffTyped', () => {
  it('reads appended text', () => {
    assert.deepEqual(diffTyped(S, `${S}hi`), { erased: 0, typed: 'hi' })
  })
  it('reads a backspace into the sentinel', () => {
    assert.deepEqual(diffTyped(S, S.slice(1)), { erased: 1, typed: '' })
  })
  it('reads an autocorrect swap as erase and retype', () => {
    assert.deepEqual(diffTyped(`${S}helo`, `${S}hello `), { erased: 1, typed: 'lo ' })
  })
  it('reads a letter typed away from the end as just that letter', () => {
    // the keyboard moved the caret into the sentinel before typing
    assert.deepEqual(diffTyped(S, '\n\na\n\n'), { erased: 0, typed: 'a' })
  })
  it('retypes the rest of a word changed in its middle', () => {
    // the desktop's caret is after "helo": an inserted l is erase o, type lo
    assert.deepEqual(diffTyped(`${S}helo`, `${S}hello`), { erased: 1, typed: 'lo' })
  })
  it('reads no change as nothing', () => {
    assert.deepEqual(diffTyped(`${S}ab`, `${S}ab`), { erased: 0, typed: '' })
  })
})

describe('typedEdits', () => {
  it('turns line breaks into Enter between the typed lines', () => {
    assert.deepEqual(typedEdits(S, `${S}ls\nexit\n`), [
      { kind: 'type', text: 'ls' },
      { kind: 'press', keys: ['enter'] },
      { kind: 'type', text: 'exit' },
      { kind: 'press', keys: ['enter'] },
    ])
  })
  it('erases before it types, so a suggestion replaces the word', () => {
    assert.deepEqual(typedEdits(`${S}nao`, `${S}não `), [
      { kind: 'press', keys: ['backspace'] },
      { kind: 'press', keys: ['backspace'] },
      { kind: 'type', text: 'ão ' },
    ])
  })
  it('sends one backspace when the keyboard erases into the sentinel', () => {
    assert.deepEqual(typedEdits(S, S.slice(1)), [{ kind: 'press', keys: ['backspace'] }])
  })
})
