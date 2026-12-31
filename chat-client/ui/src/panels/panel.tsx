import { IconButton } from '@iii-dev/console-ui'
import { ArrowLeft, X } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { useScreen } from '../screen'

export function Panel({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  const { narrow } = useScreen()
  return (
    <section aria-label={title} className="tc-side">
      <header className="tc-bar">
        {narrow ? (
          <IconButton label="Back" onClick={onClose} size="md">
            <ArrowLeft size={16} />
          </IconButton>
        ) : null}
        <span className="tc-bar__title">
          <strong>{title}</strong>
        </span>
        {narrow ? null : (
          <IconButton label="Close" onClick={onClose} size="sm">
            <X size={16} />
          </IconButton>
        )}
      </header>
      <div className="tc-panel">{children}</div>
    </section>
  )
}
