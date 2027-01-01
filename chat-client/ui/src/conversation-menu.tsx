/** The menu of a conversation, the same on its row in the list and in its header. */

import {
  DropdownMenuCheckboxItem,
  DropdownMenuItem,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubTrigger,
  Input,
  useConfirm,
} from '@iii-dev/console-ui'
import { Plus } from '@iii-workers/icons'
import { type ComponentType, Fragment, type ReactNode, useState } from 'react'
import type { Conversation } from './api'
import { type ConversationAction, conversationMenu, type OnConversation } from './conversation-actions'
import { channelName, isName } from './dialogs'
import { Field, Foot, FormDialog, useSubmit } from './form'
import { levelOf, levels } from './levels'
import { Menu, SubMenu } from './menu'
import { useChat } from './model'
import { type Screen, useScreen } from './screen'

export const setLevel = ({ act, model }: Screen, c: Conversation, level: string) =>
  act(() => model.call('conversation::notify', { conversation: c.id, level: levelOf(level) }))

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
  const [renaming, setRenaming] = useState<Conversation | null>(null)
  const { model } = screen
  return {
    on: (conversation) => ({
      conversation,
      screen,
      confirm,
      open: options.open,
      left: options.left ?? (() => {}),
      newSection: () => setAround(conversation),
      rename: () => setRenaming(conversation),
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
        {renaming ? <RenameChannel conversation={renaming} onClose={() => setRenaming(null)} /> : null}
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

function RenameChannel({ conversation: c, onClose }: { conversation: Conversation; onClose: () => void }) {
  const { model } = useScreen()
  const [name, setName] = useState(c.title)
  const { busy, error, submit } = useSubmit(onClose)
  return (
    <FormDialog
      about="For everyone, not only for you."
      onClose={onClose}
      onSubmit={submit(() => model.call('conversation::update', { conversation: c.id, name }))}
      title={`Rename #${c.title}`}
    >
      <Field label="Name">
        {(id) => (
          <Input
            autoComplete="off"
            autoFocus
            id={id}
            maxLength={60}
            onChange={(next) => setName(channelName(next))}
            value={name}
          />
        )}
      </Field>
      <Foot
        busy={busy}
        busyLabel="Saving…"
        disabled={!isName(name) || name === c.title}
        error={error}
        label="Save"
        onCancel={onClose}
      />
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
        <Plus size={18} /> New section…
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
      <Icon size={18} /> {a.label(on)}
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
      <SubMenu>
        <Sub on={on} />
      </SubMenu>
    </DropdownMenuSub>
  )
}

export function ConversationMenu({
  on,
  align = 'start',
  inHead,
}: {
  on: OnConversation
  align?: 'start' | 'end'
  /** It opens from the name in the header: under all of it, and not only under the name. */
  inHead?: boolean
}) {
  return (
    <Menu align={align} className={inHead ? 'tc-menu--talk' : undefined} sideOffset={inHead ? 24 : undefined}>
      {conversationMenu(on).map((group, i) => (
        <Fragment key={group[0].group}>
          {i > 0 ? <DropdownMenuSeparator /> : null}
          {group.map((a) => (
            <Entry action={a} key={a.id} on={on} />
          ))}
        </Fragment>
      ))}
    </Menu>
  )
}
