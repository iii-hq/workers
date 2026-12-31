import { describe, expect, it } from 'vitest'
import { asLink, hostOfLink, placeOf, storedAt, withBookmark } from '../src/links'

describe('a link that is typed or pasted', () => {
  it('is one with or without its beginning', () => {
    expect(asLink(' https://example.com/a?b=c#d ')).toBe('https://example.com/a?b=c#d')
    expect(asLink('docs.example.com/plan')).toBe('https://docs.example.com/plan')
    expect(asLink('localhost:3113/#/x')).toBe('https://localhost:3113/#/x')
    expect(asLink('http://board/')).toBe('http://board/')
    expect(asLink('iii://storage/files/plan.pdf')).toBe('iii://storage/files/plan.pdf')
  })
  it('is none when it is words, or something that runs', () => {
    const none = [
      '',
      '  ',
      'plan',
      'the plan.',
      'javascript:alert(1)',
      'data:text/html,x',
      'file:///etc',
      'iii://',
      'mailto:a@example.com',
    ]
    for (const typed of none) expect(asLink(typed)).toBeNull()
  })
  it('without a title it is called by its site', () => {
    expect(hostOfLink('https://docs.example.com/plan')).toBe('docs.example.com')
    expect(hostOfLink('http://localhost:3113/#/x')).toBe('localhost:3113')
    // The site a browser goes to, whatever stands before or after it.
    expect(hostOfLink('https://example.com@other.example/')).toBe('other.example')
    expect(hostOfLink('https://other.example\\@example.com/')).toBe('other.example')
  })
})

describe('where a link leads', () => {
  const link = (context: unknown, page = '#/worker/chat-client/chat-client') =>
    `http://localhost:3113/${page}?context=${encodeURIComponent(JSON.stringify(context))}`
  it('to a message of this chat, whoever’s machine it names', () => {
    expect(placeOf(link({ conversation: 'c', message: 'm' }))).toEqual({ conversation: 'c', message: 'm' })
    expect(placeOf(link({ conversation: 'c', message: 'm', thread: null }))).toEqual({
      conversation: 'c',
      message: 'm',
    })
    expect(placeOf(link({ join: 'ws://example.com' }))).toBeNull()
    expect(placeOf(link({ conversation: 'c' }, '#/worker/kanban/board'))).toBeNull()
    expect(placeOf('https://example.com/#/worker/chat-client/chat-client?context=%7B')).toBeNull()
    expect(placeOf('nonsense')).toBeNull()
  })
  it('to a file of Storage', () => {
    expect(storedAt('iii://storage/files/a%20b/plan.pdf')).toEqual({
      bucket: 'files',
      prefix: 'a b/',
      objectKey: 'a b/plan.pdf',
    })
    expect(storedAt('iii://storage/files')).toEqual({ bucket: 'files', prefix: '' })
    expect(storedAt('iii://other/files')).toBeNull()
  })
})

it('a changed bookmark takes its place, or comes last when somebody took it away', () => {
  const [a, b, c] = ['a', 'b', 'c'].map((title) => ({ title, url: `https://example.com/${title}` }))
  expect(withBookmark([a, b], a, c)).toEqual([c, b])
  expect(withBookmark([b], a, c)).toEqual([b, c])
  expect(withBookmark([a], null, b)).toEqual([a, b])
})
