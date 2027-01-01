import type { Hue } from './hues'

/** What somebody could ask the playground for: a card each. */
export interface Idea {
  title: string
  ask: string
  hue: Hue
}

export const IDEAS: Idea[] = [
  {
    title: 'A bakery’s morning',
    ask: 'A dashboard for my bakery: what sold this morning, what is about to run out, and a button to bake more of each thing.',
    hue: 'orange',
  },
  {
    title: 'The band’s tour',
    ask: 'A page for a small band on tour: the next show with a countdown, the road until the last one, and tickets sold for each city.',
    hue: 'fuchsia',
  },
  {
    title: 'An aquarium',
    ask: 'A panel for my aquarium: temperature and pH with their safe ranges, when each fish was fed, and a button to feed them.',
    hue: 'cyan',
  },
  {
    title: 'The chess club',
    ask: 'A chess club’s evening: the boards being played as squares, who leads the tournament, and each player’s rating over the season.',
    hue: 'lime',
  },
]

/** Which idea these words are, for the analytics: its title, or that they are the visitor's own. */
export const ideaOf = (ask: string): string => IDEAS.find((i) => i.ask === ask.trim())?.title ?? 'own words'
