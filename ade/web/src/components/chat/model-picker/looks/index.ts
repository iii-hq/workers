import { CLASSIC } from './classic'
import { LINE } from './iii'
import type { OfferedLook } from './look'
import { T3 } from './t3'

/** Every look there is. The first is the one nobody has to choose. */
export const LOOKS: ReadonlyArray<OfferedLook> = [CLASSIC, LINE, T3]
