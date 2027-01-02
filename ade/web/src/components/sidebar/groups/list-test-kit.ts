import { act } from 'react'
import type { ChatGrouping } from '@/hooks/use-chat-grouping'
import { type ChatGroup, chatGroupsOf } from '@/lib/chat-groups'
import type { Conversation } from '@/types/chat'

/** For the list's tests: what it shows, what was asked, and what to answer. */
export const engine = {
  shown: [] as Conversation[],
  show: (_conversations: Conversation[]) => {},
  calls: [] as string[],
  /** Set, every change is refused with this. */
  refuses: undefined as unknown,
  /** Set, putting a chat into a group that exists is refused with this. */
  refusesJoin: undefined as unknown,
  /** Set, putting a chat into a group or out of it waits for this. */
  wait: undefined as Promise<void> | undefined,
  /** What the engine knows beside the list: groups of chats that are not in it,
   *  or a newer look of one that is. */
  others: [] as ChatGroup[],
}

const refusal = (code: string, message: string) => ({
  error: { code: `session/${code}`, message },
})
/** The group as the engine has it. */
const there = (id: string) =>
  chatGroupsOf([
    ...engine.shown,
    ...engine.others.map((chatGroup) => ({ chatGroup })),
  ]).find((g) => g.id === id)

/** An engine that keeps the groups on the chats that are engine.shown. */
export const grouping: ChatGrouping = {
  available: true,
  save: async (saved, joining, over) => {
    engine.calls.push(`save ${saved.name} ${joining.join()}`.trim())
    if (engine.refuses) return { error: engine.refuses }
    const now = engine.refusesJoin ? 0 : (there(saved.id)?.revision ?? 0)
    if (over && over.revision !== now)
      return refusal('conflict', `group ${saved.id} is at revision ${now}`)
    const next = { ...saved, revision: (over?.revision ?? 0) + 1 }
    engine.show(
      engine.shown.map((c) =>
        c.chatGroup?.id === saved.id || joining.includes(c.id)
          ? { ...c, chatGroup: next }
          : c,
      ),
    )
    return {}
  },
  assign: async (ids, to) => {
    engine.calls.push(`assign ${ids.join()} ${to?.name ?? '-'}`)
    await engine.wait
    const refused = (to && engine.refusesJoin) || engine.refuses
    if (refused) return { error: refused }
    if (to && !there(to.id)) return refusal('not_found', to.id)
    engine.show(
      engine.shown.map((c) =>
        ids.includes(c.id) ? { ...c, chatGroup: to } : c,
      ),
    )
    return {}
  },
  remove: async (gone) => {
    engine.calls.push(`remove ${gone.name}`)
    if (engine.refuses) return { error: engine.refuses, members: [] }
    const members = engine.shown
      .filter((c) => c.chatGroup?.id === gone.id)
      .map((c) => c.id)
    engine.show(
      engine.shown.map((c) =>
        members.includes(c.id) ? { ...c, chatGroup: undefined } : c,
      ),
    )
    return { members }
  },
  list: async () =>
    chatGroupsOf([
      ...engine.shown,
      ...engine.others.map((chatGroup) => ({ chatGroup })),
    ]).map((g) => ({ ...g, session_ids: [] })),
}

export const settle = () =>
  act(async () => void (await new Promise((resolve) => setTimeout(resolve, 5))))
export const click = async (el: Element | null | undefined, detail = 1) => {
  await act(async () => {
    if (!el) throw new Error('nothing to click')
    el.dispatchEvent(new MouseEvent('click', { bubbles: true, detail }))
  })
  await settle()
}
/** However long a busy computer takes: a second at most. */
export const until = async (there: () => unknown) => {
  for (let i = 0; i < 200 && !there(); i++) await settle()
}
export const menuOf = async (el: Element | null | undefined) => {
  await act(async () => {
    el?.dispatchEvent(
      new MouseEvent('contextmenu', { bubbles: true, cancelable: true }),
    )
  })
  await until(() => document.querySelector('[role="menuitem"]'))
}
export const line = (text: string) =>
  [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')].find(
    (item) => item.textContent?.startsWith(text),
  )
export const dialog = () =>
  document.querySelector<HTMLElement>('[role="dialog"]')
export const button = (text: string) =>
  [...(dialog()?.querySelectorAll('button') ?? [])].find(
    (b) => b.textContent === text,
  )
export const write = (
  field: HTMLInputElement | null | undefined,
  value: string,
) =>
  act(async () => {
    if (!field) throw new Error('no field')
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set?.call(field, value)
    field.dispatchEvent(new Event('input', { bubbles: true }))
  })
export const nameField = () =>
  dialog()?.querySelector<HTMLInputElement>('input[maxlength]')
export const drag = async (
  from: Element | null,
  ...over: (Element | null)[]
) => {
  const send = (type: string, el: Element | null) =>
    act(async () => {
      const event = new Event(type, { bubbles: true, cancelable: true })
      Object.assign(event, { dataTransfer: { types: [], setData: () => {} } })
      el?.dispatchEvent(event)
      await new Promise((resolve) => setTimeout(resolve, 20))
      return event.defaultPrevented
    })
  await send('dragstart', from)
  let allowed = false
  for (const el of over) allowed = await send('dragover', el)
  if (allowed) await send('drop', over.at(-1) ?? null)
  await send('dragend', from)
}

export const chat = (
  id: string,
  extra: Partial<Conversation> = {},
): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  ...extra,
})
export const group = (
  id: string,
  position = 0,
  extra: Partial<ChatGroup> = {},
) => ({
  id,
  name: id,
  position,
  revision: 1,
  ...extra,
})
export const [red, blue] = [group('Red', 1), group('Blue', 2)]

export const row = (title: string) =>
  document.querySelector<HTMLElement>(`[aria-label="open ${title}"]`)
export const ids = () =>
  [...document.querySelectorAll('[data-conversation-id]')].map((r) =>
    r.getAttribute('data-conversation-id'),
  )
/** The list from top to bottom: headings in brackets, then chats. */
export const outline = () =>
  [
    ...document.querySelectorAll<HTMLElement>(
      '[data-chat-group-header], .conversation-group-header, [data-conversation-id]',
    ),
  ].map((el) =>
    el.dataset.conversationId
      ? el.dataset.conversationId
      : `[${el.textContent}]`,
  )
export const heading = (name: string) =>
  [...document.querySelectorAll<HTMLElement>('[data-chat-group-header]')].find(
    (el) => el.textContent?.includes(name),
  )
