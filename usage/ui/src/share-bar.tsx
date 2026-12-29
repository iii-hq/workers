import { amount, percent } from './usage'

/** What a sum of tokens is made of: a bar, and each part with its share. */
export function ShareBar({ label, parts }: { label: string; parts: { name: string; value: number }[] }) {
  const total = parts.reduce((sum, part) => sum + part.value, 0)
  return (
    <figure className="usage-ui-parts" aria-label={label}>
      <div className="usage-ui-whole" aria-hidden>
        {parts.map((part, at) =>
          part.value > 0 ? <i key={part.name} data-kind={at} style={{ flexGrow: part.value / total }} /> : null,
        )}
      </div>
      <dl>
        {parts.map((part, at) => (
          <div key={part.name}>
            <dt>
              <i data-kind={at} aria-hidden />
              {part.name}
            </dt>
            <dd>
              {amount(part.value, 'tokens')}
              {total > 0 ? ` · ${percent(part.value / total)}` : null}
            </dd>
          </div>
        ))}
      </dl>
    </figure>
  )
}
