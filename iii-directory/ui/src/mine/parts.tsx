import { Button, Input, StatusPanel } from '@iii-dev/console-ui'
import { copyText } from '@iii-dev/console-ui/format'
import { TriangleAlert } from '@iii-workers/icons'
import { useEffect, useId, useRef, useState } from 'react'
import { visible } from './setup'

export function StepTitle({ title }: { title: string }) {
  const ref = useRef<HTMLHeadingElement>(null)
  useEffect(() => {
    ref.current?.focus()
  }, [])
  return (
    <h2 className="dir-ui-kit-block-head" ref={ref} tabIndex={-1}>
      {title}
    </h2>
  )
}

export function Password({
  value,
  onChange,
  saving,
  busy,
}: {
  value: string
  onChange: (next: string) => void
  saving?: boolean
  busy: boolean
}) {
  const [show, setShow] = useState(false)
  const [copied, setCopied] = useState<boolean | null>(null)
  const id = useId()
  return (
    <div className="dir-ui-kit-block">
      <label htmlFor={id}>Password</label>
      <div className="dir-mine-actions">
        <Input
          id={id}
          type={show ? 'text' : 'password'}
          value={value}
          autoComplete={saving ? 'new-password' : 'off'}
          autoCapitalize="none"
          spellCheck={false}
          disabled={busy}
          onChange={(next) => {
            onChange(next)
            setCopied(null)
          }}
        />
        <Button
          type="button"
          variant="secondary"
          size="sm"
          aria-controls={id}
          aria-pressed={show}
          onClick={() => setShow(!show)}
        >
          {show ? 'Hide' : 'Show'}
        </Button>
        {saving && (
          <Button
            type="button"
            size="sm"
            variant="secondary"
            disabled={!value}
            onClick={async () => setCopied(await copyText(value))}
          >
            Copy
          </Button>
        )}
      </div>
      {copied !== null && (
        <span role="status">{copied ? 'Copied.' : 'Couldn’t copy. Show the password and copy it yourself.'}</span>
      )}
      {saving && (
        <>
          <span className="dir-ui-kit-lede">Put it in your password manager, like 1Password.</span>
          <span className="dir-ui-kit-lede">Without it you can’t open the file. iii keeps it nowhere.</span>
          {Array.from(value).length < 12 && <span role="alert">Use at least 12 characters.</span>}
        </>
      )}
    </div>
  )
}

export function LeftOut({ lines }: { lines: string[] }) {
  if (!lines.length) return null
  const counts = new Map<string, number>()
  return (
    <section className="dir-ui-kit-block" data-tone="warn" aria-label="Left out">
      <header className="dir-ui-kit-block-head">
        <TriangleAlert aria-hidden />
        Left out
      </header>
      <ul className="dir-ui-kit-issues">
        {lines.map((line) => {
          const n = (counts.get(line) ?? 0) + 1
          counts.set(line, n)
          return <li key={`${n}:${line}`}>{visible(line)}</li>
        })}
      </ul>
    </section>
  )
}

export function Failure({ message }: { message: string }) {
  return message ? (
    <div role="alert">
      <StatusPanel variant="alert" headline={message} />
    </div>
  ) : null
}
