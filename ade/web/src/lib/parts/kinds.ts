import '@/components/chat-parts/own-list'
import { chatLists } from '@/lib/chat-parts'
import { styleKind } from '@/lib/style/style-kind'
import { colorKinds } from '@/lib/theme/colors'
import type { PartKind } from './part-kind'

/** Every part of the console that comes in more than one look, with the looks
 *  the console itself offers. */
export const partKinds: readonly PartKind[] = [
  styleKind,
  chatLists,
  colorKinds.light,
  colorKinds.dark,
]
