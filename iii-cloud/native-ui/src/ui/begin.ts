/** Who may put a new project online, and the way to it. */

import { iii } from '@iii-dev/native-ui'
import { FN, type World } from '../store'

export const openNew = (): void => void iii.nav.push('new')
/** The teams where the person may make a project: a role that isn't known isn't a no. */
export const teamsOf = (world: World) =>
  (world.look().value?.teams ?? []).filter((t) => !t.role || t.role === 'owner' || t.role === 'admin')
export const mayBegin = (world: World): boolean => world.can(FN.write) && teamsOf(world).length > 0
