import { useEffectEvent, useLayoutEffect, useRef } from 'react'
import { offerForm } from '@/lib/pasted-keys/private-form'
import type { Values, View } from './model'

export function useKeptKeys(
  view: View,
  values: Values,
  locked: boolean,
  prefix: string,
  change: (id: string, value: string) => void,
) {
  const root = useRef<HTMLFormElement>(null)
  const { session_id: sessionId, form_id: formId, title } = view
  // A change to an empty field retires the old one-press choice.
  const description = JSON.stringify(view.fields
    .filter((field) => field.kind === 'secret')
    .map(({ id, label }) => ({ id, label, filled: Boolean(values[id]) })))
  const put = useEffectEvent(change)
  useLayoutEffect(() => {
    const form = root.current
    const belongs = () => form?.closest('[data-chat-session-id]')?.getAttribute('data-chat-session-id') === sessionId
    if (locked || !form || !belongs()) return
    const fields: { id: string; label: string; filled: boolean }[] = JSON.parse(description)
    if (!fields.length) return
    return offerForm(sessionId, {
      formId, title, fields,
      fill(id, value) {
        const field = fields.find((f) => f.id === id)
        if (!field || !form.isConnected || !belongs()) return false
        const node = form.elements.namedItem(`${prefix}-${id}`)
        if (!(node instanceof HTMLInputElement) || node.type !== 'password' || node.disabled) return false
        if (Boolean(node.value) !== field.filled) return false
        put(`secret/${id}`, value)
        node.focus()
        return true
      },
    })
  }, [description, formId, sessionId, title, prefix, locked])
  return root
}
