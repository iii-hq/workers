import { useSyncExternalStore } from 'react'
import { fillKeptKey } from './store'

interface SecretField {
  readonly id: string
  readonly label: string
  readonly filled?: boolean
}

interface OpenForm {
  readonly formId: string
  readonly title: string
  readonly fields: readonly SecretField[]
  readonly fill: (fieldId: string, value: string) => boolean
}

export interface FieldChoice extends SecretField {
  readonly formId: string
  readonly title: string
  readonly direct: boolean
  readonly use: (keyId: number) => boolean
}

export function trustedPress(event: Event) {
  return event.isTrusted
}

const empty: readonly FieldChoice[] = []
const forms = new Map<string, Set<OpenForm>>()
const choices = new Map<string, readonly FieldChoice[]>()
const listeners = new Set<() => void>()

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

export function usePrivateFields(sessionId: string) {
  return useSyncExternalStore(
    subscribe,
    () => choices.get(sessionId) ?? empty,
    () => empty,
  )
}

function refresh(sessionId: string, open: Set<OpenForm>) {
  const next: FieldChoice[] = []
  // A form shown twice still has just one set of fields.
  const unique = new Map([...open].map((form) => [form.formId, form]))
  for (const { formId, title, fields, fill } of unique.values()) {
    for (const { id, label, filled } of fields) {
      next.push({
        formId,
        title,
        id,
        label,
        filled,
        direct: unique.size === 1 && fields.length === 1 && !filled,
        use(keyId) {
          if (choices.get(sessionId) !== next) return false
          return fillKeptKey(sessionId, keyId, (value) => fill(id, value))
        },
      })
    }
  }
  if (next.length) choices.set(sessionId, next)
  else choices.delete(sessionId)
  for (const listener of listeners) listener()
}

/** A card offers its fields while the person can type in them. */
export function offerForm(sessionId: string, form: OpenForm) {
  const open = forms.get(sessionId) ?? new Set<OpenForm>()
  open.add(form)
  forms.set(sessionId, open)
  refresh(sessionId, open)
  return () => {
    if (!open.delete(form)) return
    if (!open.size) forms.delete(sessionId)
    refresh(sessionId, open)
  }
}
