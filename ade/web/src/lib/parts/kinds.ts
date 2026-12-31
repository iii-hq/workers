import '@/components/chat-parts/own-list'
import { chatLists } from '@/lib/chat-parts'
import type { PartKind } from './part-kind'

/** Every part of the console that comes in more than one look, with the looks
 *  the console itself offers. */
export const partKinds: readonly PartKind[] = [chatLists]
