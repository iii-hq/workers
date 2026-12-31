/** The menu of a conversation, the same on its row in the list and in its header. */

import {
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  Input,
  useConfirm,
} from '@iii-dev/console-ui'
import { Plus } from '@iii-workers/icons'
import { type ComponentType, Fragment, type ReactNode, useState } from 'react'
import type { Conversation, Level } from './api'
import { type ConversationAction, conversationMenu, type OnConversation } from './conversation-actions'
import { Field, Foot, FormDialog, useSubmit } from './form'
import { useChat } from './model'
import { type Screen, useScreen } from './screen'

const NAME_OF_LEVEL: Record<Level, string> = {
  all: 'All new messages',
  mentions: 'Mentions',
  nothing: 'Nothing',
}

/** Of what a person can be told. "default" goes with their preferences. */
export const levels = (usual: Level): { value: string; label: string }[] => [
  { value: 'default', label: `Default (${NAME_OF_LEVEL[usual]})` },
  ...Object.entries(NAME_OF_LEVEL).map(([value, label]) => ({ value, label })),
]

export const setLevel = ({ act, model }: Screen, c: Conversation, level: string) =>
  act(() => model.call('conversation::notify', { conversation: c.id, level: level === 'default' ? null : level }))

export const mute = ({ act, model }: Screen, c: Conversation, muted: boolean) =>
  act(() => model.call('conversation::mute', { conversation: c.id, muted }))

/** What the menu of a conversation needs around it: draw `dialogs` once, outside of the menus. */
export function useConversationMenu(options: { open?: boolean; left?: () => void } = {}): {
  on: (conversation: Conversation) => OnConversation
  dialogs: ReactNode
} {
  const screen = useScreen()
  const { confirm, dialog } = useConfirm()
  const [around, setAround] = useState<Conversation | null>(null)
  const { model } = screen
  return {
    on: (conversation) => ({
      conversation,
      screen,
      confirm,
      open: options.open,
      left: options.left ?? (() => {}),
      newSection: () => setAround(conversation),
    }),
    dialogs: (
      <>
        {dialog}
        {around ? (
          <SectionName
            label="Create"
            onClose={() => setAround(null)}
            onSave={(name) => model.call('section::set', { name, add: [around.id] })}
            title="New section"
          />
        ) : null}
      </>
    ),
  }
}

/** The name of a section: of a new one, or another for one there is. */
export function SectionName({
  title,
  label,
  name: before = '',
  onSave,
  onClose,
}: {
  title: string
  label: string
  name?: string
  onSave: (name: string) => Promise<unknown>
  onClose: () => void
}) {
  const [name, setName] = useState(before)
  const { busy, error, submit } = useSubmit(onClose)
  return (
    <FormDialog
      about="A part of your own list. Only you see it."
      onClose={onClose}
      onSubmit={submit(() => onSave(name.trim()))}
      title={title}
    >
      <Field label="Name">
        {(id) => <Input autoComplete="off" autoFocus id={id} maxLength={60} onChange={setName} value={name} />}
      </Field>
      <Foot busy={busy} busyLabel="Saving…" disabled={!name.trim()} error={error} label={label} onCancel={onClose} />
    </FormDialog>
  )
}

function Sections({ on }: { on: OnConversation }) {
  const { conversation: c, screen } = on
  const sections = useChat(screen.model, (s) => s.sections)
  const now = c.starred ? '' : sections.some((s) => s.id === c.section) ? c.section : 'none'
  const move = (to: string) =>
    screen.act(() => screen.model.call('section::set', to === 'none' ? { take: [c.id] } : { id: to, add: [c.id] }))
  return (
    <>
      <DropdownMenuRadioGroup onValueChange={(to) => void move(to)} value={now ?? 'none'}>
        <DropdownMenuRadioItem closeOnClick value="none">
          {c.kind === 'direct' ? 'Direct messages' : 'Channels'}
        </DropdownMenuRadioItem>
        {sections.map((s) => (
          <DropdownMenuRadioItem closeOnClick key={s.id} value={s.id}>
            <span className="tc-menu__name">{s.name}</span>
          </DropdownMenuRadioItem>
        ))}
      </DropdownMenuRadioGroup>
      <DropdownMenuSeparator />
      <DropdownMenuItem onSelect={on.newSection}>
        <Plus size={16} /> New section…
      </DropdownMenuItem>
    </>
  )
}

function Notifications({ on: { conversation: c, screen } }: { on: OnConversation }) {
  const usual = useChat(screen.model, (s) => s.level)
  return (
    <>
      <DropdownMenuRadioGroup onValueChange={(to) => void setLevel(screen, c, to)} value={c.level ?? 'default'}>
        {levels(usual).map(({ value, label }) => (
          <DropdownMenuRadioItem closeOnClick key={value} value={value}>
            {label}
          </DropdownMenuRadioItem>
        ))}
      </DropdownMenuRadioGroup>
      <DropdownMenuSeparator />
      <DropdownMenuCheckboxItem closeOnClick checked={c.muted} onCheckedChange={(muted) => void mute(screen, c, muted)}>
        Mute
      </DropdownMenuCheckboxItem>
    </>
  )
}

const SUBS: Record<NonNullable<ConversationAction['sub']>, ComponentType<{ on: OnConversation }>> = {
  sections: Sections,
  notifications: Notifications,
}

function Entry({ action: a, on }: { action: ConversationAction; on: OnConversation }) {
  const Icon = a.icon(on)
  const words = (
    <>
      <Icon size={16} /> {a.label(on)}
    </>
  )
  if (!a.sub) {
    return (
      <DropdownMenuItem disabled={a.waits?.(on)} onSelect={() => void a.run?.(on)}>
        {words}
      </DropdownMenuItem>
    )
  }
  const Sub = SUBS[a.sub]
  return (
    <DropdownMenuSub>
      <DropdownMenuSubTrigger>{words}</DropdownMenuSubTrigger>
      <DropdownMenuSubContent className="tc-menu tc-menu--sub">
        <Sub on={on} />
      </DropdownMenuSubContent>
    </DropdownMenuSub>
  )
}

export function ConversationMenu({ on, align = 'start' }: { on: OnConversation; align?: 'start' | 'end' }) {
  return (
    <DropdownMenuContent align={align} className="tc-menu">
      {conversationMenu(on).map((group, i) => (
        <Fragment key={group[0].group}>
          {i > 0 ? <DropdownMenuSeparator /> : null}
          {group.map((a) => (
            <Entry action={a} key={a.id} on={on} />
          ))}
        </Fragment>
      ))}
    </DropdownMenuContent>
  )
}
