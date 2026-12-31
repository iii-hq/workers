/** What was begun, what goes out by itself, and what was sent, wherever that was. */
import {
  Button,
  Column,
  createEffect,
  createList,
  createSignal,
  EmptyState,
  IconButton,
  type IconName,
  iii,
  type JsonObject,
  ListRow,
  onCleanup,
  Page,
  Row,
  Sheet,
  Show,
  Spinner,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { NEEDS_A_MACHINE } from '../../../ui/src/later'
import type { DraftItem, Hit, Place, Scheduled } from '../api'
import { act, call, say } from '../api'
import { Ago, type Line, Lines, line, Tabs } from '../lines'
import { lineOf, named } from '../names'
import { glyphOf, type Look, lookOf, NO_LOOK } from '../parts'
import { conversation } from '../state'
import { pickTime, place, WhenChips } from '../when'
import { begun, keyOf, scheduled, setDraft, textIn } from '../writing'

const PARTS = ['drafts', 'scheduled', 'sent'] as const

const capital = (words: string) => words.charAt(0).toUpperCase() + words.slice(1)
const where = (at: Pick<Place, 'title' | 'kind' | 'thread'> | null) =>
  at
    ? `${at.kind === 'direct' ? '' : '#'}${at.title}${at.thread ? ', in a thread' : ''}`
    : 'a conversation you are not in'

/** A person is their picture; a channel, or several people, a tile. */
const looks = (at: Pick<Place, 'conversation' | 'kind'> | null): Look => {
  const c = conversation(at?.conversation ?? null)
  return c ? lookOf(c) : { ...NO_LOOK, icon: at ? glyphOf(at.kind) : 'message-circle' }
}

/** The person is not in the conversation any more: the words are theirs still. The list may know it before the draft. */
const isGone = (d: DraftItem & { gone?: boolean }) => !!d.gone || !conversation(d.conversation)

const draftLine = (d: DraftItem) =>
  line(keyOf(d), named(d.text), {
    ...looks(d),
    subtitle: isGone(d) ? `You are not in ${where(d)} any more` : where(d),
    at: d.at,
    more: true,
    to: { conversation: d.conversation, thread: d.thread ?? undefined },
  })

const scheduledLine = (s: Scheduled) =>
  line(s.id, named(s.text), {
    ...looks(s.place),
    subtitle: `${s.problem ? 'Not sent' : capital(s.words)} · ${where(s.place)}`,
    subtitleTone: s.problem ? 'warning' : 'faint',
    act: s.problem ? 'Send now' : '',
    more: true,
    to: { conversation: s.place?.conversation ?? '', thread: s.place?.thread ?? undefined },
  })

const sentLine = ({ message: m, title, kind }: Hit) =>
  line(m.id, lineOf(m), {
    ...looks({ conversation: m.conversation, kind }),
    subtitle: where({ title, kind, thread: m.thread }),
    at: m.at,
    to: { conversation: m.conversation, message: m.id, thread: m.thread ?? undefined },
  })

/** Goes to where something is written. Going back leads here again. */
function goTo({ conversation, thread }: Line['to']) {
  if (conversation)
    void (thread ? iii.nav.push('thread', { conversation, message: thread }) : iii.nav.push('place', { conversation }))
}

const now = (s: Scheduled) => act(() => call('schedule::change', { id: s.id, now: true, ...place() }), `later ${s.id}`)

/** What a row's "…" opens. */
type Opened =
  | { is: 'draft'; of: DraftItem }
  | { is: 'scheduled'; of: Scheduled }
  | { is: 'time'; of: Scheduled }
  | { is: 'edit'; of: Scheduled }

const TITLES = { draft: 'Draft', scheduled: 'Message', time: 'Change the time', edit: 'Edit the message' }

function More(props: { opened: Opened | null; show: (next: Opened | null) => void }) {
  const [text, setText] = createSignal('')
  const [busy, setBusy] = createSignal(false)
  const close = () => props.show(null)
  const Item = (p: { testTag: string; icon: IconName; title: string; danger?: boolean; onPress: () => void }) => (
    <ListRow
      testTag={p.testTag}
      padding={[0, 1]}
      icon={p.icon}
      title={p.title}
      tone={p.danger ? 'danger' : undefined}
      onPress={p.onPress}
    />
  )
  const copy = async (d: DraftItem) => {
    close()
    if (await act(() => iii.clipboard.writeText(textIn(keyOf(d)) || d.text))) iii.ui.toast('Copied')
  }
  const deleteDraft = async (d: DraftItem) => {
    // What the field here has is newer than the row.
    const words = textIn(keyOf(d)) || d.text
    close()
    if (!(await act(() => setDraft(d, ''), `draft ${keyOf(d)}`))) return
    if (await iii.ui.toast('Draft deleted', { action: 'Undo' })) await act(() => setDraft(d, words))
  }
  const deleteScheduled = async (s: Scheduled) => {
    // Its time has passed: it could not be put back.
    if (s.problem || !s.place) {
      const yes = await iii.ui.confirm({
        title: 'Delete this message?',
        message: 'It was not sent. This cannot be undone.',
        confirm: 'Delete',
        destructive: true,
      })
      if (yes && (await act(() => call('schedule::remove', { id: s.id }), `later ${s.id}`))) close()
      return
    }
    const { conversation, thread } = s.place
    close()
    if (!(await act(() => call('schedule::remove', { id: s.id }), `later ${s.id}`))) return
    if (await iii.ui.toast('Message deleted', { action: 'Undo' }))
      await act(() =>
        call('schedule::add', { conversation, ...(thread ? { thread } : {}), text: s.text, at: s.at, ...place() }),
      )
  }
  const change = async (s: Scheduled, at: number) => {
    close()
    await act(() => call('schedule::change', { id: s.id, at, ...place() }), `later ${s.id}`)
  }
  const pick = async (s: Scheduled) => {
    close()
    const moment = await pickTime({
      title: 'Change the time',
      subject: named(s.text),
      button: 'Change the time',
      says: 'Goes out {when}.',
      note: NEEDS_A_MACHINE,
      purpose: 'send',
      from: s.problem ? undefined : s.local,
    })
    if (moment) await change(s, moment.at)
  }
  const save = async (s: Scheduled) => {
    if (busy()) return
    setBusy(true)
    if (await act(() => call('schedule::change', { id: s.id, text: text().trim(), ...place() }))) close()
    setBusy(false)
  }
  const Entries = (p: { opened: Opened }) => {
    const o = p.opened
    switch (o.is) {
      case 'draft':
        return (
          <Column>
            <Show
              when={!isGone(o.of)}
              fallback={<Item testTag="copy" icon="copy" title="Copy" onPress={() => void copy(o.of)} />}
            >
              <Item
                testTag="edit"
                icon="pencil"
                title="Edit"
                onPress={() => {
                  close()
                  goTo(draftLine(o.of).to)
                }}
              />
            </Show>
            <Item testTag="delete" icon="trash-2" title="Delete" danger onPress={() => void deleteDraft(o.of)} />
          </Column>
        )
      case 'scheduled':
        return (
          <Column>
            <Item
              testTag="edit"
              icon="pencil"
              title="Edit"
              onPress={() => {
                setText(o.of.text)
                props.show({ is: 'edit', of: o.of })
              }}
            />
            <Item
              testTag="now"
              icon="send"
              title="Send now"
              onPress={() => {
                close()
                void now(o.of)
              }}
            />
            <Item
              testTag="time"
              icon="calendar-clock"
              title="Change the time"
              onPress={() => props.show({ is: 'time', of: o.of })}
            />
            <Item testTag="delete" icon="trash-2" title="Delete" danger onPress={() => void deleteScheduled(o.of)} />
          </Column>
        )
      case 'time':
        return (
          <Column gap={12}>
            <Text role="small" tone="muted" text={NEEDS_A_MACHINE} />
            <WhenChips
              purpose="send"
              onChoose={(moment) => void (moment && change(o.of, moment.at))}
              onPick={() => void pick(o.of)}
            />
          </Column>
        )
      case 'edit':
        return (
          <Column gap={12} padding={[0, 0, 16, 0]}>
            <TextField testTag="words" autofocus lines={4} value={text()} onChange={setText} />
            <Button
              testTag="save"
              kind="primary"
              enabled={!busy() && text().trim() !== '' && text().trim() !== o.of.text}
              onPress={() => void save(o.of)}
            >
              Save
            </Button>
          </Column>
        )
    }
  }
  return (
    <Sheet
      testTag="more"
      open={props.opened !== null}
      title={props.opened ? TITLES[props.opened.is] : ''}
      onDismiss={close}
    >
      <Show when={props.opened} keyed>
        {(opened) => <Entries opened={opened} />}
      </Show>
    </Sheet>
  )
}

export function DraftsPage(props: { params: JsonObject }) {
  const asked = PARTS.indexOf(props.params?.tab as (typeof PARTS)[number])
  const [at, setAt] = createSignal(asked >= 0 ? asked : begun().length === 0 && scheduled().length > 0 ? 1 : 0)
  const [sent, setSent] = createSignal<Hit[] | null>(null)
  const [more, setMore] = createSignal(false)
  const [error, setError] = createSignal<string | null>(null)
  const [opened, setOpened] = createSignal<Opened | null>(null)
  let here = true
  onCleanup(() => {
    here = false
  })
  const read = async (before?: number) => {
    const page = await call<{ hits: Hit[]; more: boolean }>('message::sent', before ? { before } : {})
    if (!here) return
    setSent((all) => [...(before ? (all ?? []) : []), ...page.hits])
    setMore(page.more)
  }
  const begin = () => {
    setError(null)
    read().catch((e) => here && setError(say(e)))
  }
  createEffect((had: boolean) => {
    if (had || at() !== 2) return had
    begin()
    return true
  }, false)

  const list = createList<Line>({ key: 'key', kind: 'kind' })
  createEffect(() => {
    if (at() === 0) list.set(begun().map(draftLine))
    else if (at() === 1) list.set(scheduled().map(scheduledLine))
    else list.set((sent() ?? []).map(sentLine))
  })
  const problems = () => (at() === 1 ? [...new Set(scheduled().flatMap((s) => s.problem ?? []))].join('\n') : '')
  const open = (key: string) => {
    const draft = at() === 0 && begun().find((d) => keyOf(d) === key)
    const message = at() === 1 && scheduled().find((s) => s.id === key)
    if (draft) setOpened({ is: 'draft', of: draft })
    if (message) setOpened({ is: 'scheduled', of: message })
  }
  const Empty = () => (
    <>
      <Show when={at() === 0}>
        <EmptyState
          icon="pencil"
          title="No drafts"
          description="What you write and don't send waits here, on all your machines."
        />
      </Show>
      <Show when={at() === 1}>
        <EmptyState
          icon="calendar-clock"
          title="Nothing is waiting to be sent"
          description="Write a message, and choose Send later in the menu beside the field."
        />
      </Show>
      <Show when={at() === 2 && error()}>
        <EmptyState
          icon="circle-alert"
          title="What you sent could not be read"
          description={error() ?? ''}
          actions={
            <Button testTag="again" onPress={begin}>
              Try again
            </Button>
          }
        />
      </Show>
      <Show when={at() === 2 && !error()}>
        <Show when={sent()} fallback={<Spinner padding={32} />}>
          <EmptyState
            icon="send"
            title="Nothing sent in the last 30 days"
            description="Every message you send shows here for a month."
          />
        </Show>
      </Show>
    </>
  )
  return (
    <Page
      testTag="drafts-page"
      title="Drafts and sent"
      top={
        <Tabs
          of={[
            { label: 'Drafts', count: begun().length },
            { label: 'Scheduled', count: scheduled().length },
            { label: 'Sent' },
          ]}
          at={at()}
          onSelect={setAt}
        />
      }
    >
      <Lines
        testTag="written"
        source={list}
        onOpen={(row) =>
          at() === 0 && begun().some((d) => keyOf(d) === row.key && isGone(d)) ? open(row.key) : goTo(row.to)
        }
        onHold={(row) => open(row.key)}
        trailing={(row) => (
          <Row gap={4} align="center">
            <Ago row={row} />
            <Button
              testTag="send-now"
              visible={row.hasAct}
              small
              text={row.act}
              onPress={(item: Line) => {
                const message = scheduled().find((s) => s.id === item.key)
                if (message) void now(message)
              }}
            />
            <IconButton
              visible={row.more}
              icon="ellipsis"
              label="More"
              size={28}
              tone="faint"
              onPress={(item: Line) => open(item.key)}
            />
          </Row>
        )}
        footer={
          <Column padding={[8, 16]}>
            <Text testTag="problems" visible={problems() !== ''} role="small" tone="muted" text={problems()} />
            <Show when={at() === 2 && more()}>
              <Button testTag="earlier" small onPress={() => void act(() => read(sent()?.slice(-1)[0]?.message.at))}>
                Show earlier ones
              </Button>
            </Show>
          </Column>
        }
        empty={<Empty />}
      />
      <More opened={opened()} show={setOpened} />
    </Page>
  )
}
