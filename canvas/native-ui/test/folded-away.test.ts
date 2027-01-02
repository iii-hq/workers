import { describe } from 'vitest'
import { folded } from './folded'

describe('with the panel put away', () => folded({ side: 'away' }))
