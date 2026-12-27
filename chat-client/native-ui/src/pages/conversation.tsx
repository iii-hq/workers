import {
  Button,
  createMemo,
  createSignal,
  IconButton,
  iii,
  type JsonObject,
  Page,
  Show,
  StatusPanel,
  Text,
} from '@iii-dev/native-ui'
import type { Conversation, Message } from '../api'
import { act, call } from '../api'
import { conversation, me, readLists, setOpen } from '../state'
import { useTalk } from '../talk'
import { Composer, Messages } from './messages'

/** In place of the field: why nothing can be written, and what to do about it. */
export function Closed(props: { conversation: Conversation }) {
  const c = () => props.conversation
  return (
    <Show
      when={c().member || c().archived}
      fallback={
        <StatusPanel
          testTag="not-in"
          variant="info"
          headline={`You are reading #${c().title}`}
          detail="Join it to write and to see it among your channels."
          padding={[8, 12]}
          action={
            <Button
              testTag="join"
              small
              kind="primary"
              onPress={() =>
                void act(async () => (await call('conversation::join', { conversation: c().id }), await readLists()))
              }
            >
              Join
            </Button>
          }
        />
      }
    >
      <StatusPanel
        testTag="closed"
        variant={c().archived ? 'info' : 'warn'}
        headline={c().archived ? 'This channel is archived' : 'You cannot write here now'}
        detail={c().archived ? 'It can be read, not written in.' : c().blocked}
        padding={[8, 12]}
      />
    </Show>
  )
}

export const canWrite = (c: Conversation) => c.member && !c.archived && !c.blocked

export function ConversationView(props: { id: string }) {
  const c = createMemo(() => conversation(props.id))
  const talk = useTalk(props.id, null, c()?.unread ? (c()?.seen ?? 0) : 0)
  const [editing, setEditing] = createSignal<Message | null>(null)
  const others = () => c()?.people.filter((p) => p.name !== me()?.name) ?? []
  const subtitle = () => {
    const now = c()
    if (!now) return null
    if (now.kind === 'direct') return others().length > 1 ? `${now.people.length} people` : null
    return now.topic || `${now.people.length} ${now.people.length === 1 ? 'person' : 'people'}`
  }
  const menu = async () => {
    const now = c()
    if (!now) return
    const actions = [
      {
        label: now.muted ? 'Unmute' : 'Mute',
        icon: now.muted ? 'bell' : 'volume-x',
        run: () => call('conversation::mute', { conversation: now.id, muted: !now.muted }),
      },
      { label: 'People', icon: 'users', run: () => iii.nav.push('members', { conversation: now.id }) },
      ...(now.kind === 'direct' || now.main
        ? []
        : [
            {
              label: 'Leave channel',
              icon: 'log-out',
              destructive: true,
              run: async () => {
                const yes = await iii.ui.confirm({
                  title: `Leave #${now.title}?`,
                  message:
                    now.kind === 'private'
                      ? 'To come back, somebody in it has to add you.'
                      : 'You can join again when you want.',
                  confirm: 'Leave',
                  destructive: true,
                })
                if (!yes) return
                await call('conversation::leave', { conversation: now.id })
                setOpen(null)
              },
            },
          ]),
    ]
    const which = await iii.ui.actionMenu(null, { title: now.title, actions: actions.map(({ run: _, ...a }) => a) })
    if (which >= 0) await act(async () => (await actions[which].run(), await readLists()))
  }
  return (
    <Page
      testTag="conversation"
      title={c() ? `${c()?.kind === 'direct' ? '' : '#'}${c()?.title}` : 'Conversation'}
      subtitle={subtitle()}
      actions={
        <IconButton
          testTag="conversation-menu"
          icon="ellipsis-vertical"
          label="More"
          visible={!!c()?.member}
          onPress={() => void menu()}
        />
      }
      bottom={
        <Show when={c()} keyed={false}>
          {(now) => (
            <Show when={canWrite(now())} fallback={<Closed conversation={now()} />}>
              <Composer
                conversation={now()}
                thread={null}
                editing={editing()}
                onEdited={() => setEditing(null)}
                typing={talk.typing()}
              />
            </Show>
          )}
        </Show>
      }
    >
      <Show when={(c()?.locked ?? 0) > 0}>
        <Text role="micro" tone="muted" padding={[6, 12]}>
          {c()?.locked === 1 ? 'One earlier message' : `${c()?.locked} earlier messages`} can't be opened here:
          encrypted before you or this machine could read them.
        </Text>
      </Show>
      <Messages talk={talk} thread={false} onEdit={setEditing} />
    </Page>
  )
}

export function ThreadPage(props: { params: JsonObject }) {
  const id = String(props.params.conversation)
  const root = String(props.params.message)
  const c = createMemo(() => conversation(id))
  const talk = useTalk(id, root, 0)
  const [editing, setEditing] = createSignal<Message | null>(null)
  return (
    <Page
      testTag="thread"
      title="Thread"
      subtitle={c() ? `${c()?.kind === 'direct' ? '' : '#'}${c()?.title}` : null}
      bottom={
        <Show when={c()} keyed={false}>
          {(now) => (
            <Show when={canWrite(now())} fallback={<Closed conversation={now()} />}>
              <Composer
                conversation={now()}
                thread={root}
                editing={editing()}
                onEdited={() => setEditing(null)}
                typing={talk.typing()}
              />
            </Show>
          )}
        </Show>
      }
    >
      <Messages talk={talk} thread onEdit={setEditing} />
    </Page>
  )
}
