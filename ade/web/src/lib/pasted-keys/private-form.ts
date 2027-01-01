import { fillKeptKey } from './store'

export const FORM_EVENT = 'iii:private-form'
export const WHO_EVENT = 'iii:private-form-who'

interface SecretField {
  readonly id: string
  readonly label: string
  readonly filled?: true
}

type PrivateFormDetail = {
  readonly v: 1
  readonly sessionId: string
  readonly formId: string
} & (
  | {
      readonly state: 'open'
      readonly title: string
      readonly fields: readonly SecretField[]
      readonly fill: (fieldId: string, value: string) => boolean
    }
  | { readonly state: 'closed' }
)

function nonempty(value: unknown): value is string {
  return typeof value === 'string' && value.trim() !== ''
}

export function isPrivateFormDetail(value: unknown): value is PrivateFormDetail {
  if (typeof value !== 'object' || !value) return false
  const detail = value as Record<string, unknown>
  if (
    detail.v !== 1 ||
    !nonempty(detail.sessionId) ||
    !nonempty(detail.formId)
  ) {
    return false
  }
  if (detail.state === 'closed') return true
  if (
    detail.state !== 'open' ||
    typeof detail.title !== 'string' ||
    typeof detail.fill !== 'function' ||
    !Array.isArray(detail.fields)
  ) {
    return false
  }
  const ids = new Set<string>()
  for (const field of detail.fields) {
    if (
      !nonempty(field?.id) ||
      ids.has(field.id) ||
      typeof field.label !== 'string' ||
      (field.filled !== undefined && field.filled !== true)
    ) {
      return false
    }
    ids.add(field.id)
  }
  return true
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

type OpenForm = Extract<PrivateFormDetail, { state: 'open' }>

export function watchPrivateForms(
  pane: Element,
  sessionId: string,
  update: (choices: readonly FieldChoice[]) => void,
) {
  const forms = new Map<string, { from: Element; detail: OpenForm }>()
  const belongs = (from: Element) => {
    const scope = from.closest('[data-iii-ui]')
    return (
      pane.isConnected &&
      pane.getAttribute('data-chat-session-id') === sessionId &&
      from.closest('[data-chat-session-id]') === pane &&
      scope?.getAttribute('data-iii-ui') === 'harness' &&
      pane.contains(scope)
    )
  }

  // Each announcement replaces the choices, including their fill callbacks.
  let choices: FieldChoice[] = []
  function announce() {
    choices = []
    for (const { from, detail } of forms.values()) {
      const { formId, title, fields } = detail
      for (const { id, label, filled } of fields) {
        const choice: FieldChoice = {
          formId,
          title,
          id,
          label,
          filled,
          direct: forms.size === 1 && fields.length === 1 && !filled,
          use(keyId) {
            if (!choices.includes(choice) || !belongs(from)) return false
            return fillKeptKey(sessionId, keyId, (value) => {
              try {
                return detail.fill(id, value) === true
              } catch {
                return false
              }
            })
          },
        }
        choices.push(choice)
      }
    }
    update(choices)
  }

  const hear = (event: Event) => {
    const from = event.target
    if (!(from instanceof Element) || !belongs(from)) return
    const detail: unknown = event instanceof CustomEvent ? event.detail : null
    if (!isPrivateFormDetail(detail) || detail.sessionId !== sessionId) return
    if (detail.state === 'open') forms.set(detail.formId, { from, detail })
    else {
      if (forms.get(detail.formId)?.from !== from) return
      forms.delete(detail.formId)
    }
    announce()
  }
  pane.addEventListener(FORM_EVENT, hear)
  return () => {
    choices = []
    forms.clear()
    pane.removeEventListener(FORM_EVENT, hear)
  }
}
