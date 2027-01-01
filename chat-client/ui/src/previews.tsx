/** What the pages behind a message's links say of themselves. The sender's machine read them: nothing is asked of the web. */

import { IconButton } from '@iii-dev/console-ui'
import { X } from '@iii-workers/icons'
import type { FileInfo, Message, Preview } from './api'
import { useFile } from './files'
import { useScreen } from './screen'

/** More than these only make a message long. */
const MOST = 3

export function Previews({ message: m, canWrite }: { message: Message; canWrite: boolean }) {
  const { model, act } = useScreen()
  // Somebody else wrote it: only a page of the web is a link.
  const shown = m.previews.filter((p) => /^https?:\/\//i.test(p.url)).slice(0, MOST)
  return shown.map((p) => (
    <Card
      key={p.url}
      message={m}
      onRemove={
        m.mine && canWrite && m.seq > 0
          ? () => {
              const previews = m.previews.filter((other) => other.url !== p.url).map((other) => other.url)
              void act(() => model.call('message::edit', { message: m.id, previews }))
            }
          : undefined
      }
      preview={p}
    />
  ))
}

function Card({ message, preview: p, onRemove }: { message: Message; preview: Preview; onRemove?: () => void }) {
  return (
    <div className="tc-preview">
      <a
        className="tc-preview__open"
        href={p.url}
        rel="noopener noreferrer"
        target="_blank"
        title={`${p.site}\n${p.url}`}
      >
        {p.image ? <Picture file={p.image} message={message} /> : null}
        <span className="tc-preview__about">
          <span className="tc-preview__title">{p.title || p.url}</span>
          <span className="tc-preview__text">{p.text || p.site}</span>
        </span>
      </a>
      {onRemove ? (
        <span className="tc-preview__off">
          <IconButton label="Remove this preview" onClick={onRemove} size="xs">
            <X size={16} />
          </IconButton>
        </span>
      ) : null}
    </div>
  )
}

function Picture({ message, file }: { message: Message; file: FileInfo }) {
  const { place, url } = useFile<HTMLSpanElement>(message, file)
  return (
    <span className="tc-preview__picture" ref={place}>
      {url ? <img alt="" src={url} /> : null}
    </span>
  )
}
