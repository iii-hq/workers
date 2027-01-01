/* What a preview shows for a file it cannot show: why, and the way to the
   text. */

import { Button } from '@iii-dev/console-ui'
import { Code } from '@iii-workers/icons'
import { PaneNotice, type PaneNoticeProps } from './PaneNotice'

export const LOSSY_NOTE = 'Some characters are missing because the file is not saved as UTF-8.'

export function ShowSource({ onShowSource }: { onShowSource: () => void }) {
  return (
    <Button type="button" variant="ghost" size="sm" onClick={onShowSource}>
      <Code aria-hidden="true" />
      Show source
    </Button>
  )
}

export function PreviewNotice({ onShowSource, ...notice }: Omit<PaneNoticeProps, 'actions'> & { onShowSource: () => void }) {
  return (
    <PaneNotice
      {...notice}
      actions={<ShowSource onShowSource={onShowSource} />}
    />
  )
}
