import { expect, it } from 'vitest'
import { placeOf, scopeFor } from './places'

it.each([
  ['ada/app', 'repo:ada/app'],
  ['https://github.com/Ada/App', 'repo:ada/app'],
  [' group/team/app ', 'repo:group/team/app'],
  ['https://github.com/ada/app', 'repo:ada/app'],
  ['https://ada:made-up@github.com/ada/app.git', 'repo:ada/app'],
  ['git@github.com:ada/app.git', 'repo:ada/app'],
  ['ssh://git@github.com:22/ada/app.git/', 'repo:ada/app'],
  ['app', null],
  ['ada/my app', null],
  ['https://github.com/ada', null],
  ['', null],
])('reads the repository out of %s', (typed, scope) => {
  expect(scopeFor('repo', typed)).toBe(scope)
})

it('takes a channel and an account as they are typed', () => {
  expect(scopeFor('channel', ' #design ')).toBe('channel:#design')
  expect(scopeFor('account', 'ada@example.com')).toBe('account:ada@example.com')
  expect(scopeFor('channel', '  ')).toBeNull()
})

it('names a saved place in words', () => {
  const projects = [{ id: 'p1', name: 'Atlas' }]
  expect(placeOf('project:p1', projects)).toEqual({ scope: 'project:p1', name: 'Atlas', what: null })
  expect(placeOf('repo:ada/app')).toMatchObject({ name: 'ada/app', what: 'Repository' })
  expect(placeOf('project:gone', projects)).toMatchObject({ name: 'project:gone', what: 'A project that is gone' })
  expect(placeOf('team:blue')).toMatchObject({ name: 'team:blue', what: 'Another place' })
})
