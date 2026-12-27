/** The same as in `beside.test.ts`, inside of an environment: a file of its own, to run beside it. */
import { describe } from 'vitest'
import { everyRoom } from './beside'
import { INSIDE, pagesIn } from './pages'

describe('what is inside of an environment', () => everyRoom(INSIDE, pagesIn))
