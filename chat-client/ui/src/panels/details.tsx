import { Button, IconButton, Input, Select, SettingsField, SettingsList, Switch, useConfirm } from '@iii-dev/console-ui'
import { formatDateTime } from '@iii-dev/console-ui/format'
import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import { PenLine, UserPlus, X } from '@iii-workers/icons'
import { type FormEvent, useRef, useState } from 'react'
import type { Conversation } from '../api'
import { ActButton } from '../bits'
import { BookmarksGroup } from '../bookmarks'
import { conversationButtons } from '../conversation-actions'
import { mute, setLevel, useConversationMenu } from '../conversation-menu'
import { AddPeople, channelName, isName } from '../dialogs'
import { Field, useEscape } from '../form'
import { Group } from '../invites'
import { levels } from '../levels'
import { useChat } from '../model'
import { Line } from '../rich'
import { type DetailsTab, type Screen, useScreen } from '../screen'
import { Files } from './files'
import { Panel, PanelTabs } from './panel'
import { GONE, PersonRow } from './people'
import { Pins } from './pins'

/** What a conversation is, who is in it, and what everyone here finds again. */
export function Details({
  conversation: c,
  tab: wanted,
  onClose,
}: {
  conversation: Conversation
  tab?: DetailsTab
  onClose: () => void
}) {
  const { show, status } = useScreen()
  const channel = c.kind !== 'direct'
  const tabs: { id: DetailsTab; label: string; count?: number }[] = [
    { id: 'about', label: 'About' },
    ...(channel || c.people.length > 2 ? [{ id: 'people' as const, label: 'People' }] : []),
    ...(status.can.pins || c.pins > 0 ? [{ id: 'pins' as const, label: 'Pins', count: c.pins }] : []),
    { id: 'files', label: 'Files' },
  ]
  const tab = tabs.find((t) => t.id === wanted)?.id ?? 'about'
  return (
    <Panel
      about={kindOf(c)}
      onClose={onClose}
      tabs={<PanelTabs onChange={(next) => show({ is: 'details', tab: next })} tabs={tabs} value={tab} />}
      title={channel ? `#${c.title}` : c.title}
    >
      {tab === 'people' ? (
        <People conversation={c} />
      ) : tab === 'pins' ? (
        <Pins conversation={c} />
      ) : tab === 'files' ? (
        <Files conversation={c} />
      ) : (
        <About conversation={c} onClose={onClose} />
      )}
    </Panel>
  )
}

/** "Private, 4 people". */
function kindOf(c: Conversation): string {
  const many = `${c.people.length} ${c.people.length === 1 ? 'person' : 'people'}`
  if (c.people.length === 1 && c.kind === 'direct') return 'Only you can read it'
  return `${c.kind === 'open' ? 'Open' : 'Private'}, ${many}`
}

/** Whether what a conversation is can be changed from here. */
const canChange = ({ status, outside }: Screen, c: Conversation) => c.member && !c.archived && status.online && !outside

function About({ conversation: c, onClose }: { conversation: Conversation; onClose: () => void }) {
  const screen = useScreen()
  const { model, act, outside } = screen
  const [editing, setEditing] = useState(false)
  /** The button the form came from: the keyboard goes on there. */
  const edit = useRef<HTMLButtonElement>(null)
  const edited = () => {
    setEditing(false)
    requestAnimationFrame(() => edit.current?.focus())
  }
  const { on, dialogs } = useConversationMenu({ left: onClose })
  const usual = useChat(model, (s) => s.level)
  const format = useDateTimeFormat()
  const made = formatDateTime(c.created_at, { date: { dateStyle: 'long' }, time: false }, format)
  const buttons = conversationButtons(on(c))
  return (
    <>
      {dialogs}
      {c.kind === 'direct' ? (
        <Group title="About">
          <p className="tc-panel__faint">
            Encrypted on your machines. The server keeps what it cannot read, and knows who writes to whom and when.
          </p>
        </Group>
      ) : editing ? (
        <EditChannel
          conversation={c}
          onDone={edited}
          onSave={(payload) => act(() => model.call('conversation::update', { conversation: c.id, ...payload }))}
        />
      ) : (
        <Group
          action={
            canChange(screen, c) && !c.main ? (
              <Button onClick={() => setEditing(true)} ref={edit} size="sm" variant="secondary">
                <PenLine size={16} /> Edit
              </Button>
            ) : null
          }
          title="Topic"
        >
          <p className="tc-panel__text" dir="auto">
            {c.topic ? <Line text={c.topic} /> : 'Nobody has said what this channel is for yet.'}
          </p>
          <p className="tc-panel__faint">
            {c.main ? null : `Created by ${c.created_by.display_name} on ${made}. `}
            {c.kind === 'private'
              ? 'Private: only the people in it can see it, and it is encrypted on your machines.'
              : 'Open: everyone on the team can find, read and join it, and whoever runs the team’s server could read it, too.'}
          </p>
        </Group>
      )}
      {c.member && !outside ? (
        <Group title="Notifications">
          <SettingsList className="tc-switch">
            <SettingsField
              controlSize="fit"
              label="Notify me about"
              layout="inline"
              renderControl={(control) => (
                <Select
                  {...control}
                  className="tc-level"
                  onChange={(level) => void setLevel(screen, c, level)}
                  options={levels(usual)}
                  value={c.level ?? 'default'}
                />
              )}
            />
            <SettingsField
              controlSize="fit"
              description="No notices and no count, unless somebody names you."
              label="Mute"
              layout="inline"
              renderControl={(control) => (
                <Switch {...control} checked={c.muted} onChange={(e) => void mute(screen, c, e.target.checked)} />
              )}
            />
          </SettingsList>
        </Group>
      ) : null}
      <BookmarksGroup conversation={c} />
      {buttons.length > 0 ? (
        <div className="tc-panel__actions">
          {buttons.map((a) => {
            const Icon = a.icon(on(c))
            return (
              <ActButton
                disabled={a.waits?.(on(c))}
                key={a.id}
                onAct={() => a.run?.(on(c))}
                size="sm"
                variant="secondary"
              >
                <Icon size={16} /> {a.button?.(on(c))}
              </ActButton>
            )
          })}
        </div>
      ) : null}
    </>
  )
}

function People({ conversation: c }: { conversation: Conversation }) {
  const screen = useScreen()
  const { model, people, me, act, openPerson } = screen
  const { confirm, dialog } = useConfirm()
  const [adding, setAdding] = useState(false)
  const channel = c.kind !== 'direct'
  const can = channel && canChange(screen, c)
  return (
    <Group
      action={
        can ? (
          <Button onClick={() => setAdding(true)} size="sm" variant="secondary">
            <UserPlus size={16} /> Add
          </Button>
        ) : null
      }
      title={`${c.people.length} ${c.people.length === 1 ? 'person' : 'people'}`}
    >
      {dialog}
      <ul className="tc-people">
        {c.people.map((ref) => {
          const p = people.find((x) => x.name === ref.name)
          return (
            <li key={ref.name}>
              <PersonRow onOpen={() => openPerson(ref.name)} person={p ?? { ...GONE, ...ref }} />
              {can && !c.main && ref.name !== me?.name ? (
                <IconButton
                  label={`Remove ${ref.display_name} from this channel`}
                  onClick={async () => {
                    const yes = await confirm({
                      title: `Remove ${ref.display_name} from #${c.title}?`,
                      description:
                        c.kind === 'private'
                          ? 'They cannot read it any more. What they read here goes from their machines, too.'
                          : 'They can still read it, and join again.',
                      confirmLabel: 'Remove',
                      tone: 'danger',
                    })
                    if (yes)
                      await act(() => model.call('conversation::remove', { conversation: c.id, person: ref.name }))
                  }}
                  size="sm"
                >
                  <X size={16} />
                </IconButton>
              ) : null}
            </li>
          )
        })}
      </ul>
      {adding ? <AddPeople conversation={c} onClose={() => setAdding(false)} /> : null}
    </Group>
  )
}

function EditChannel({
  conversation: c,
  onSave,
  onDone,
}: {
  conversation: Conversation
  onSave: (payload: Record<string, unknown>) => Promise<boolean>
  onDone: () => void
}) {
  const [name, setName] = useState(c.title)
  const [topic, setTopic] = useState(c.topic)
  const [saving, setSaving] = useState(false)
  const { onKeyDown, dialog } = useEscape(name !== c.title || topic !== c.topic, onDone)
  const submit = async (e: FormEvent) => {
    e.preventDefault()
    if (saving) return
    const payload = {
      ...(name !== c.title ? { name } : {}),
      ...(topic.trim() !== c.topic ? { topic: topic.trim() } : {}),
    }
    setSaving(true)
    const saved = Object.keys(payload).length === 0 || (await onSave(payload))
    setSaving(false)
    if (saved) onDone()
  }
  return (
    <>
      {dialog}
      <form className="tc-form" onKeyDown={onKeyDown} onSubmit={submit}>
        <Field label="Name">
          {(id) => (
            <Input autoFocus id={id} maxLength={60} onChange={(next) => setName(channelName(next))} value={name} />
          )}
        </Field>
        <Field label="What it is for">
          {(id) => <Input id={id} maxLength={250} onChange={setTopic} value={topic} />}
        </Field>
        <div className="tc-form__foot">
          <Button onClick={onDone} size="sm" type="button" variant="secondary">
            Cancel
          </Button>
          <Button disabled={saving || !isName(name)} size="sm" type="submit" variant="primary">
            {saving ? 'Saving…' : 'Save'}
          </Button>
        </div>
      </form>
    </>
  )
}
