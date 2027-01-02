/*! @license Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE. */

import { useLayoutEffect, useRef } from 'react'
import { Input } from '@/components/shadcn/input'
import { Textarea } from '@/components/shadcn/textarea'
import { trustedPress } from '@/lib/pasted-keys/private-form'
import type { Field } from './model'

function page(where?: string) {
  if (!where) return
  try {
    const url = new URL(where)
    if (url.protocol === 'https:' && !url.username && !url.password) return url
  } catch {
    return
  }
}

interface Props {
  id: string
  field: Field
  value: string
  error?: string
  disabled: boolean
  change: (value: string) => void
  save: () => void
}

export function PrivateField({
  id,
  field,
  value,
  error,
  disabled,
  change,
  save,
}: Props) {
  const input = useRef<HTMLInputElement>(null)
  const area = useRef<HTMLTextAreaElement>(null)
  const secret = field.kind === 'secret'
  const multiline = secret && /[\r\n]/.test(value)
  const shown = multiline ? '••••••••' : value
  const link = page(field.where)
  const tooShort =
    secret && value.trim() !== '' && Array.from(value.trim()).length < 4
  // Write only the live property. A default value would also appear in the markup.
  useLayoutEffect(() => {
    const node = input.current ?? area.current
    if (node && node.value !== shown) node.value = shown
  }, [shown])
  useLayoutEffect(() => {
    const node = input.current ?? area.current
    return () => {
      if (node) node.value = ''
    }
  }, [])
  const common = {
    id,
    autoComplete: 'off',
    autoCapitalize: 'off',
    autoCorrect: 'off',
    spellCheck: false,
    'data-1p-ignore': true,
    'data-lpignore': 'true',
    'data-bwignore': true,
    'aria-invalid': error ? true : undefined,
    'aria-describedby': `${id}-note`,
    required: true,
    disabled,
  }
  return (
    <div className="grid min-w-0 gap-1">
      <div className="flex flex-wrap justify-between gap-x-2 gap-y-1 text-body font-medium">
        <label htmlFor={id}>{field.label}</label>
        {link && !field.fixed_by && (
          <a
            className="text-ink-faint underline underline-offset-2"
            href={link.href}
            target="_blank"
            rel="noopener noreferrer"
          >
            Find it on {link.host}
          </a>
        )}
      </div>
      {field.fixed_by ? (
        <div id={id}>
          <bdi>{field.suggested}</bdi> · Set by “{field.fixed_by}”
        </div>
      ) : field.kind === 'address' ? (
        <Textarea
          {...common}
          ref={area}
          rows={3}
          onChange={(event) => change(event.currentTarget.value)}
        />
      ) : (
        <Input
          {...common}
          ref={input}
          type={
            secret ? 'password' : field.kind === 'phone' ? 'tel' : field.kind
          }
          readOnly={multiline}
          onChange={(event) => change(event.currentTarget.value)}
          onKeyDown={(event) => {
            if (event.nativeEvent.isComposing) return
            if (
              multiline &&
              (event.key === 'Backspace' || event.key === 'Delete')
            )
              change('')
            if (event.key !== 'Enter') return
            event.preventDefault()
            event.stopPropagation()
            if (trustedPress(event.nativeEvent) && !event.repeat) save()
          }}
          onPaste={(event) => {
            if (!secret) return
            const pasted = event.clipboardData.getData('text/plain')
            if (!multiline && !/[\r\n]/.test(pasted)) return
            event.preventDefault()
            const node = event.currentTarget
            if (pasted)
              change(
                multiline
                  ? pasted
                  : value.slice(0, node.selectionStart ?? 0) +
                      pasted +
                      value.slice(node.selectionEnd ?? 0),
              )
          }}
        />
      )}
      <div id={`${id}-note`} className="text-body text-ink-faint">
        {field.suggested && !field.fixed_by && value === field.suggested && (
          <p>Suggested by the agent</p>
        )}
        {field.hint && <p>{field.hint}</p>}
        {multiline && (
          <p>
            Several lines hidden. Paste to replace or press Backspace to clear.
          </p>
        )}
        {tooShort && <p>Too short for a key.</p>}
        {error && (
          <p role="alert" className="text-destructive-ink">
            {error}
          </p>
        )}
      </div>
    </div>
  )
}
