import {
  Avatar,
  Button,
  Card,
  Column,
  createMemo,
  createSignal,
  Icon,
  IconButton,
  iii,
  type JSX,
  type JsonObject,
  type NodeRef,
  Page,
  Row,
  Show,
  StatusPanel,
  Text,
} from '@iii-dev/native-ui'
import type { Conversation, Message } from '../api'
import { act, call } from '../api'
import { conversation, me, outside, readLists, setOpen } from '../state'
import { type Talk, useTalk } from '../talk'
import { Composer, Messages } from './messages'

/** What stands in place of the field, with the one thing to do about it. */
const Instead = (props: { testTag: string; title: string; words?: string; children: JSX.Element }) => (
  <Card testTag={props.testTag} padding={[10, 12]}>
    <Row gap={12} align="center">
      <Column gap={2} weight={1}>
        <Text role="strong">{props.title}</Text>
        <Text role="small" tone="muted" visible={!!props.words} text={props.words ?? ''} />
      </Column>
      {props.children}
    </Row>
  </Card>
)

/** In place of the field: why nothing can be written, and what to do about it. */
export function Closed(props: { conversation: Conversation }) {
  const c = () => props.conversation
  const join = () =>
    act(async () => {
      await call('conversation::join', { conversation: c().id })
      await readLists()
    })
  return (
    <Column padding={[8, 12]}>
      <Show when={outside()}>
        <Instead testTag="read-only" title={c().blocked ?? ''}>
          <Button testTag="let-in-here" small onPress={() => void iii.nav.push('let-in')}>
            Let it in
          </Button>
        </Instead>
      </Show>
      <Show when={!outside() && !c().member && !c().archived}>
        <Instead
          testTag="not-in"
          title={`You are reading #${c().title}`}
          words="Join it to write and to be told of new messages."
        >
          <Button testTag="join" small kind="primary" onPress={() => void join()}>
            Join channel
          </Button>
        </Instead>
      </Show>
      <Show when={!outside() && (c().member || c().archived)}>
        <StatusPanel
          testTag="closed"
          variant={c().archived ? 'info' : 'warn'}
          headline={c().archived ? 'This channel is archived' : 'You cannot write here now'}
          detail={c().archived ? 'It can be read, not written in.' : c().blocked}
        />
      </Show>
    </Column>
  )
}

export const canWrite = (c: Conversation) => c.member && !c.archived && !c.blocked

/** Under the title: who is writing now, or what the page says when nobody is. It takes no room of its own. */
const under = (talk: Talk, words: string | null | undefined) =>
  talk.typing() ? `${talk.typing()} is writing…` : words || null

/** What nobody else can read says so where one looks to know where one is. */
const sealed = (c: Conversation | undefined, words: string) =>
  c && c.kind !== 'open' ? [words, 'encrypted'].filter(Boolean).join(' · ') : words

export function ConversationView(props: { id: string }) {
  const c = createMemo(() => conversation(props.id))
  const talk = useTalk(props.id, null, c()?.unread ? (c()?.seen ?? 0) : 0)
  const [editing, setEditing] = createSignal<Message | null>(null)
  const writable = () => {
    const now = c()
    return !!now && canWrite(now)
  }
  const others = () => c()?.people.filter((p) => p.name !== me()?.name) ?? []
  const subtitle = () => {
    const now = c()
    if (!now) return null
    if (now.kind === 'direct') return others().length > 1 ? `${now.people.length} people, encrypted` : 'Encrypted'
    return sealed(now, now.topic || `${now.people.length} ${now.people.length === 1 ? 'person' : 'people'}`)
  }
  let more: NodeRef | undefined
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
    const which = await iii.ui.actionMenu(more ?? null, {
      title: now.title,
      actions: actions.map(({ run: _, ...a }) => a),
    })
    if (which >= 0)
      await act(async () => {
        await actions[which].run()
        await readLists()
      })
  }
  return (
    <Page
      testTag="conversation"
      title={c() ? `${c()?.kind === 'direct' ? '' : '#'}${c()?.title}` : 'Conversation'}
      subtitle={under(talk, subtitle())}
      leading={
        <Show when={c()?.kind === 'direct'}>
          <Avatar
            name={others().length > 1 ? '' : (c()?.title ?? '')}
            icon={others().length > 1 ? 'users' : null}
            size={28}
            alignSelf="center"
          />
        </Show>
      }
      actions={
        <IconButton
          testTag="conversation-menu"
          ref={(node) => {
            more = node
          }}
          icon="ellipsis-vertical"
          label="More"
          visible={!!c()?.member && !outside()}
          onPress={() => void menu()}
        />
      }
      bottom={
        <Show when={c()} keyed={false}>
          {(now) => (
            <Show when={canWrite(now())} fallback={<Closed conversation={now()} />}>
              <Composer conversation={now()} thread={null} editing={editing()} onEdited={() => setEditing(null)} />
            </Show>
          )}
        </Show>
      }
    >
      <Show when={(c()?.locked ?? 0) > 0}>
        <Row gap={8} padding={[10, 12, 0, 12]}>
          <Icon name="lock" size={14} tone="muted" />
          <Text role="small" tone="muted" weight={1}>
            {c()?.locked === 1 ? 'One earlier message' : `${c()?.locked} earlier messages`} can't be opened here:
            encrypted before you or this machine could read them.
          </Text>
        </Row>
      </Show>
      <Messages talk={talk} thread={false} writable={writable()} onEdit={setEditing} />
    </Page>
  )
}

export function ThreadPage(props: { params: JsonObject }) {
  const id = String(props.params.conversation)
  const root = String(props.params.message)
  const c = createMemo(() => conversation(id))
  const talk = useTalk(id, root, 0)
  const [editing, setEditing] = createSignal<Message | null>(null)
  const writable = () => {
    const now = c()
    return !!now && canWrite(now)
  }
  return (
    <Page
      testTag="thread"
      title="Thread"
      subtitle={under(talk, c() ? `${c()?.kind === 'direct' ? '' : '#'}${c()?.title}` : null)}
      bottom={
        <Show when={c()} keyed={false}>
          {(now) => (
            <Show when={canWrite(now())} fallback={<Closed conversation={now()} />}>
              <Composer conversation={now()} thread={root} editing={editing()} onEdited={() => setEditing(null)} />
            </Show>
          )}
        </Show>
      }
    >
      <Messages talk={talk} thread writable={writable()} onEdit={setEditing} />
    </Page>
  )
}
