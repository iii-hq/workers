// @vitest-environment jsdom
import { afterEach, expect, it } from 'vitest'
import { isCaretAtStart } from './caret-at-start'

afterEach(() => {
  document.body.innerHTML = ''
})

const at = (html: string, path: number[], offset: number) => {
  document.body.innerHTML = `<div contenteditable="true">${html}</div>`
  const box = document.body.firstElementChild as HTMLElement
  const node = path.reduce<Node>((from, i) => from.childNodes[i], box)
  document.getSelection()?.collapse(node, offset)
  return isCaretAtStart(box)
}

it.each([
  ['an empty box', '<p><br></p>', [0], 0, true],
  ['the first word', '<p>pears</p>', [0, 0], 0, true],
  ['a later letter', '<p>pears</p>', [0, 0], 2, false],
  ['the second line', '<p>pears</p><p>plums</p>', [1, 0], 0, false],
  ['a line under a blank one', '<p><br></p><p>plums</p>', [1, 0], 0, false],
  ['behind a file', '<p><span>plan.txt</span> x</p>', [0, 1], 0, false],
])('knows %s', (_name, html, path, offset, start) => {
  expect(at(html, path, offset)).toBe(start)
})

it('is not at the start with something selected', () => {
  at('<p>pears</p>', [0, 0], 0)
  const box = document.body.firstElementChild as HTMLElement
  document.getSelection()?.selectAllChildren(box)
  expect(isCaretAtStart(box)).toBe(false)
})
