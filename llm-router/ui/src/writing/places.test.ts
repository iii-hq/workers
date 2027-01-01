import { expect, it } from 'vitest'
import { asSaved, placeOf, scopeFor } from './places'

it.each([
  ['ada/app', 'repo:ada/app'],
  ['https://github.com/Ada/App', 'repo:ada/app'],
  [' group/team/app ', 'repo:group/team/app'],
  ['https://github.com/ada/app', 'repo:ada/app'],
  ['https://ada:made-up@github.com/ada/app.git', 'repo:ada/app'],
  ['git@github.com:ada/app.git', 'repo:ada/app'],
  ['ssh://git@github.com:22/ada/app.git/', 'repo:ada/app'],
  ['github.com/ada/app', 'repo:ada/app'],
  ['www.github.com/ada/app/', 'repo:ada/app'],
  ['https://github.com/Ada/App/tree/main/src', 'repo:ada/app'],
  ['https://github.com/ada/app/pull/12#issuecomment-1', 'repo:ada/app'],
  ['https://github.com/ada/app?tab=readme', 'repo:ada/app'],
  ['https://gitlab.com/group/team/app/-/merge_requests/3', 'repo:group/team/app'],
  ['gitlab.example.com/group/team/app', 'repo:group/team/app'],
  ['github.com/ada', null],
  ['app', null],
  ['ada/my app', null],
  ['https://github.com/ada', null],
  ['', null],
])('reads the repository out of %s', (typed, scope) => {
  expect(scopeFor('repo', typed)).toBe(scope)
})

it('takes the spelling a repository is saved under', () => {
  expect(asSaved('repo:ada/app', ['repo:Ada/App', 'repo:o/n'])).toBe('repo:Ada/App')
  expect(asSaved('repo:ada/app', ['repo:Ada/App', 'repo:ada/app'])).toBe('repo:ada/app')
  expect(asSaved('channel:#Design', ['channel:#design'])).toBe('channel:#Design')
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
