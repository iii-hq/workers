import { CLASSIC } from './classic/offer'
import { LINE } from './iii/offer'
import type { OfferedLook } from './look'
import { T3 } from './t3/offer'

const ALL = [CLASSIC, LINE, T3] as const

export type LookId = (typeof ALL)[number]['id']

/** Every look there is. The first is the one nobody has to choose. */
export const LOOKS: ReadonlyArray<OfferedLook & { id: LookId }> = ALL
