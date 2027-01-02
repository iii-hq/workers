import { ExternalLink } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import type { ChangedFile } from '../../types'
import { webUrl } from '../ServiceLink'
import { useCode } from './code-context'

/** A link to a file, or to the pull request, on its service. */
export function OpenThere({
  file,
  children,
}: {
  file?: Pick<ChangedFile, 'url'>
  children?: ReactNode
}) {
  const { url, host } = useCode().answer.item
  const href = webUrl(file?.url) ?? webUrl(url)
  if (!href) return null
  return (
    <a
      className="inline-flex items-center gap-1 text-primary hover:underline"
      href={href}
      target="_blank"
      rel="noopener noreferrer"
    >
      {children ?? `Open on ${host}`}
      <ExternalLink aria-hidden className="size-4" />
    </a>
  )
}
