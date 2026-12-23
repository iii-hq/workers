import { megabytes, type Part } from './choices'

/** A program of others in a download, with its license, read before the yes. */
export function PartLicense({ part }: { part: Part }) {
  if (!part.license) return null
  return (
    <span className="voice-row-hint">
      {part.name}, {megabytes(part.size_bytes)}:{' '}
      {part.source
        ? <a className="voice-link" href={part.source} target="_blank" rel="noreferrer">{part.license}</a>
        : part.license}
    </span>
  )
}
