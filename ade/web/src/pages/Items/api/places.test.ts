import { expect, it } from 'vitest'
import { askedFor } from './places'

const at = (worker: string, host: string) => ({ worker, host })
const SOURCES = [
  at('github', 'github.com'),
  at('gitlab', 'gitlab.com'),
  at('gitlab', 'code.example'),
]
const WORKERS = ['github', 'gitlab']

it('asks everybody for everything while no place is chosen', () => {
  expect(askedFor(WORKERS, SOURCES, [])).toEqual([
    { worker: 'github' },
    { worker: 'gitlab' },
  ])
})

it('asks each worker for what is on its own hosts, and says on which', () => {
  const places = [
    { host: 'github.com', scope: 'acme/shop' },
    { host: 'GitLab.com', scope: 'acme/web/shop' },
    { host: 'code.example', scope: 'acme/web/shop' },
  ]
  expect(askedFor(WORKERS, SOURCES, places)).toEqual([
    { worker: 'github', places: ['github.com/acme/shop'] },
    {
      worker: 'gitlab',
      places: ['GitLab.com/acme/web/shop', 'code.example/acme/web/shop'],
    },
  ])
})

it('tells nobody of a place on another service', () => {
  const place = { host: 'github.com', scope: 'acme/secret' }
  expect(askedFor(WORKERS, SOURCES, [place])).toEqual([
    { worker: 'github', places: ['github.com/acme/secret'] },
  ])
  // Nobody is signed in there any more.
  expect(askedFor(['gitlab'], SOURCES, [place])).toEqual([])
})
