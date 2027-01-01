/** Seen on an iPhone, where a tab was as wide as a screen and a quarter, and a card narrower than the others. */
import { describe } from 'vitest'
import { everyRoom } from './beside'
import { PAGES, SCENES } from './pages'

describe('what is outside of an environment', () => everyRoom(SCENES, () => PAGES, ['everything else refused']))
