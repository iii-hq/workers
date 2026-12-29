import type { Source } from '../types'

/** Two hosts can have the same scope. */
export interface Place {
  host: string
  scope: string
}

/** A worker, and what it is asked for of the chosen places. */
export interface Asked {
  worker: string
  places?: string[]
}

export const placeKey = ({ host, scope }: Place) =>
  `${host}/${scope}`.toLowerCase()

/** Whether an account is where a place is. */
export const isOn = (
  source: Pick<Source, 'host'>,
  { host }: Pick<Place, 'host'>,
) => source.host.toLowerCase() === host.toLowerCase()

/** Of a place as a worker is asked for it. */
export const placeOf = (name: string): Place => {
  const at = name.indexOf('/')
  return { host: name.slice(0, at), scope: name.slice(at + 1) }
}

export const samePlace = (a: Place, b: Place) => placeKey(a) === placeKey(b)

/**
 * Each worker is asked for what is on its own hosts, and one that has none of
 * the places isn't asked: no service learns of another one's projects, and one
 * name a worker can't read doesn't cost its whole list.
 */
export function askedFor(
  workers: readonly string[],
  sources: readonly (Pick<Source, 'host'> & { worker: string })[],
  places: readonly Place[],
): Asked[] {
  if (places.length === 0) return workers.map((worker) => ({ worker }))
  return workers.flatMap((worker) => {
    const own = places.filter((place) =>
      sources.some((source) => source.worker === worker && isOn(source, place)),
    )
    return own.length > 0
      ? [{ worker, places: own.map(({ host, scope }) => `${host}/${scope}`) }]
      : []
  })
}
