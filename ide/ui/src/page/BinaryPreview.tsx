/* A file that is no text: shown or played by the browser, or read by a worker. */

import { ErrorBoundary, type Host } from '@iii-dev/console-ui'
import type { ReactNode } from 'react'
import { formatBytes } from '@iii-dev/console-ui/format'
import { FileWarning } from '@iii-workers/icons'
import { type DocumentKept, DocumentPreview } from './document/DocumentPreview'
import { FontPreview } from './FontPreview'
import type { BinaryKind } from './file-kinds'
import { ImagePreview } from './image-preview'
import { MediaPreview } from './MediaPreview'
import { PaneNotice } from './PaneNotice'
import { PdfPreview } from './PdfPreview'
import type { PreviewState } from './preview-state'

export interface BinaryFile {
  kind: BinaryKind
  /** An object URL the page made for the tab and revokes with it. */
  url: string
  blob: Blob
}

interface BinaryPreviewProps {
  host: Host
  file: BinaryFile
  name: string
  size: number | null
  state: PreviewState
  /** The pane's buttons for a file that cannot be shown. */
  waysOn?: ReactNode
}

function Body({ host, file, name, size, state, waysOn }: BinaryPreviewProps) {
  switch (file.kind) {
    case 'image':
      return <ImagePreview src={file.url} name={name} description={size !== null ? formatBytes(size) : undefined} />
    case 'audio':
    case 'video':
      return <MediaPreview kind={file.kind} url={file.url} name={name} state={state} waysOn={waysOn} />
    case 'font':
      return <FontPreview url={file.url} name={name} waysOn={waysOn} />
    case 'document':
      state.model ??= {}
      return <DocumentPreview host={host} blob={file.blob} name={name} kept={state.model as DocumentKept} state={state} waysOn={waysOn} />
    case 'pdf':
      return <PdfPreview host={host} url={file.url} blob={file.blob} name={name} state={state} />
  }
}

export function BinaryPreview(props: BinaryPreviewProps) {
  return (
    <ErrorBoundary
      fallback={() => <PaneNotice Icon={FileWarning} tone="warn" title="This preview failed" path={props.name} detail="Something in the file is more than its preview can show." actions={props.waysOn} />}
    >
      <Body {...props} />
    </ErrorBoundary>
  )
}
