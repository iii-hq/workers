/** The marks of the buttons over the field. */
import { expect, test } from 'vitest'
import { closed, goesOn, isOn, withMark } from '../src/marks'

test('a mark goes around the last word, and off again', () => {
  expect(withMark('ship it now', 'bold')).toBe('ship it **now**')
  expect(withMark('ship it **now**', 'bold')).toBe('ship it now')
  expect(withMark('(now', 'italic')).toBe('(_now_')
  expect(withMark('call run()', 'code')).toBe('call `run()`')
  // One in the other, and never across.
  expect(withMark('**now**', 'italic')).toBe('_**now**_')
  expect(withMark('**now', 'italic')).toBe('**_now_')
  expect(withMark('**_now_', 'bold')).toBe('**_now_**')
})

test('after a space it begins where one writes on, and nothing in it is nothing', () => {
  expect(withMark('', 'bold')).toBe('**')
  expect(withMark('ship ', 'bold')).toBe('ship **')
  expect(withMark('ship **', 'bold')).toBe('ship ')
  expect(withMark('ship 🚀', 'bold')).toBe('ship 🚀 **')
  expect(isOn('ship **it', 'bold')).toBe(true)
})

test('what a button began is closed, and what the person wrote is theirs', () => {
  const bold = new Set(['bold'] as const)
  expect(closed('**left open', bold)).toBe('**left open**')
  expect(closed('**left open\nand on', bold)).toBe('**left open**\nand on')
  expect(closed('done **', bold)).toBe('done')
  expect(closed('**all _of it', new Set(['bold', 'italic'] as const))).toBe('**all _of it_**')
  expect(closed('5 ** 2 and ~~', bold)).toBe('5 ** 2 and ~~**')
  expect(closed('5 ** 2 and ~~ or _x', new Set())).toBe('5 ** 2 and ~~ or _x')
})

test('a list goes on with the next line, and ends with one that has no words', () => {
  const typed = (text: string) => goesOn(text, `${text}\n`)
  expect(typed('- one')).toBe('- one\n- ')
  expect(typed('first\n2. two')).toBe('first\n2. two\n3. ')
  expect(typed('- one\n- ')).toBe('- one\n')
  expect(typed('no list')).toBe('no list\n')
  // Only at the end: the app does not say where the caret is.
  expect(goesOn('- one\n- two', '- one\n\n- two')).toBe('- one\n\n- two')
  expect(goesOn('- one', '- one\ntwo')).toBe('- one\ntwo')
})
