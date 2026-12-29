import { chatLists } from '@/lib/chat-parts'
import type { PartKind } from './part-kind'

/** Every part of the console that comes in more than one look. */
export const partKinds: readonly PartKind[] = [chatLists]
