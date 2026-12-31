import { Button, IconButton, Input, useConfirm } from '@iii-dev/console-ui'
import { PenLine, UserPlus, X } from '@iii-workers/icons'
import { type FormEvent, useState } from 'react'
import type { Conversation } from '../api'
import { ActButton, SwitchRow } from '../bits'
import { conversationMenu, type OnConversation } from '../conversation-actions'
import { AddPeople, channelName, isName } from '../dialogs'
import { Field } from '../form'
import { Group } from '../invites'
import { useScreen } from '../screen'
import { Panel } from './panel'
import { GONE, PersonRow } from './people'

export function Details({ conversation: c, onClose }: { conversation: Conversation; onClose: () => void }) {
  const screen = useScreen()
  const { model, people, me, act, openPerson, status, outside } = screen
  const { confirm, dialog } = useConfirm()
  const [adding, setAdding] = useState(false)
  const [editing, setEditing] = useState(false)
  const channel = c.kind !== 'direct'
  const can = c.member && !c.archived && status.online && !outside
  const change = (payload: Record<string, unknown>) =>
    act(() => model.call('conversation::update', { conversation: c.id, ...payload }))
  const on: OnConversation = { conversation: c, screen, confirm, left: onClose }
  const actions = conversationMenu(on).flat()
  return (
    <Panel onClose={onClose} title={channel ? `#${c.title}` : c.title}>
      {dialog}
      {channel ? (
        editing ? (
          <EditChannel conversation={c} onDone={() => setEditing(false)} onSave={change} />
        ) : (
          <Group
            action={
              can && !c.main ? (
                <Button onClick={() => setEditing(true)} size="sm" variant="secondary">
                  <PenLine size={16} /> Edit
                </Button>
              ) : null
            }
            title="About"
          >
            <p className="tc-panel__text">{c.topic || 'Nobody has said what this channel is for yet.'}</p>
            <p className="tc-panel__faint">
              {c.kind === 'private'
                ? 'Private: only the people below can see it, and it is encrypted on your machines.'
                : 'Open: everyone on the team can find, read and join it, and whoever runs the team’s server could read it, too.'}
            </p>
          </Group>
        )
      ) : (
        <Group title="About">
          <p className="tc-panel__faint">
            Encrypted on your machines. The server keeps what it cannot read, and knows who writes to whom and when.
          </p>
        </Group>
      )}
      {c.member && !outside ? (
        <SwitchRow
          checked={c.muted}
          description="No notices and no count, unless somebody names you."
          label="Mute"
          onChange={(muted) => void act(() => model.call('conversation::mute', { conversation: c.id, muted }))}
        />
      ) : null}
      <Group
        action={
          channel && can ? (
            <Button onClick={() => setAdding(true)} size="sm" variant="secondary">
              <UserPlus size={16} /> Add
            </Button>
          ) : null
        }
        title={`${c.people.length} ${c.people.length === 1 ? 'person' : 'people'}`}
      >
        <ul className="tc-people">
          {c.people.map((ref) => {
            const p = people.find((x) => x.name === ref.name)
            return (
              <li key={ref.name}>
                <PersonRow onOpen={() => openPerson(ref.name)} person={p ?? { ...GONE, ...ref }} />
                {channel && can && !c.main && ref.name !== me?.name ? (
                  <IconButton
                    label={`Remove ${ref.display_name} from this channel`}
                    onClick={async () => {
                      const yes = await confirm({
                        title: `Remove ${ref.display_name} from #${c.title}?`,
                        description:
                          c.kind === 'private'
                            ? 'They keep what they already read, and cannot read what is said from now on.'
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
      </Group>
      {actions.length > 0 ? (
        <div className="tc-panel__actions">
          {actions.map((a) => {
            const Icon = a.icon(on)
            return (
              <ActButton disabled={a.waits?.(on)} key={a.id} onAct={() => a.run(on)} size="sm" variant="secondary">
                <Icon size={16} /> {a.label(on)}
              </ActButton>
            )
          })}
        </div>
      ) : null}
      {adding ? <AddPeople conversation={c} onClose={() => setAdding(false)} /> : null}
    </Panel>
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
    <form className="tc-form" onSubmit={submit}>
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
  )
}
