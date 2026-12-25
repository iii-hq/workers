/* Rich text: a text file, edited as its source, that reads as a document. */

import { FileText } from '@iii-workers/icons'
import { LOSSY_NOTE, PreviewNotice, ShowSource } from '../PreviewNotice'
import { type PreviewFile, previewModel } from '../preview-state'
import { type DocumentKept, DocumentPreview } from './DocumentPreview'

export function RtfPreview({ host, path, contents, state, firstLines, lossy, onShowSource }: PreviewFile) {
  // The buffer, not the file: the preview follows edits not saved yet.
  const { blob, kept } = previewModel(state, path, contents, () => ({ blob: new Blob([contents]), kept: {} as DocumentKept }))
  if (firstLines !== undefined) {
    return (
      <PreviewNotice
        Icon={FileText}
        title="This file is too large to show"
        path={path}
        detail="Only its first lines were read, and the rest is needed to make sense of them."
        onShowSource={onShowSource}
      />
    )
  }
  return (
    <DocumentPreview
      host={host}
      blob={blob}
      name={path}
      kept={kept}
      state={state}
      note={lossy ? LOSSY_NOTE : undefined}
      waysOn={<ShowSource onShowSource={onShowSource} />}
    />
  )
}
