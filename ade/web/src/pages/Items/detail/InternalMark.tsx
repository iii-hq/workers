import { Badge } from '@/components/shadcn/badge'
import { Hint } from '../list/hint'
import type { Talk, TalkReply } from '../types'
import { isInternal } from './talk-order'

/** Nobody should repeat in public what only the team may read. */
export function InternalMark({ entry }: { entry: Talk | TalkReply }) {
  return isInternal(entry) ? (
    <Hint label="Not everybody who sees this can read this comment">
      <Badge variant="outline">Internal</Badge>
    </Hint>
  ) : null
}
