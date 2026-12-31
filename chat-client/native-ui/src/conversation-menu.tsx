/** The menu of a conversation, the same on its row in the list and in its header, with the sheets it opens. */
import {
  Button,
  Column,
  createSignal,
  For,
  Icon,
  iii,
  type JSX,
  ListRow,
  type NodeRef,
  Sheet,
  Show,
  Switch,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { levelOf, levels } from '../../ui/src/levels'
import type { Conversation, Section } from './api'
import { act, call } from './api'
import { type Asks, menuOf, type OnConversation } from './conversation-actions'
import { conversation, sections, usual } from './state'

/** The rows of a sheet: it brings its own sides. */
const FLUSH: [number, number] = [0, 1]

export const nameOf = (c: Conversation) => (c.kind === 'direct' ? c.title : `#${c.title}`)

/** What a page needs to show the menu of a conversation. `sheets` is drawn once, in the page itself. */
export function useConversationMenu(options: Pick<OnConversation, 'shown' | 'left'> = {}): {
  on: (c: Conversation) => OnConversation
  show: (c: Conversation, anchor?: NodeRef | null) => Promise<void>
  sheets: () => JSX.Element
} {
  const [asked, ask] = createSignal<{ what: Asks; id: string } | null>(null)
  const on = (c: Conversation): OnConversation => ({
    ...options,
    conversation: c,
    ask: (what) => ask({ what, id: c.id }),
  })
  const close = () => ask(null)
  const about = () => conversation(asked()?.id ?? null)
  return {
    on,
    show: async (c, anchor = null) => {
      const actions = menuOf(on(c))
      if (actions.length === 0) return
      const which = await iii.ui.actionMenu(anchor, {
        title: nameOf(c),
        actions: actions.map(({ run: _, ...a }) => a),
      })
      if (which >= 0) await act(async () => actions[which].run())
    },
    sheets: () => (
      <>
        <SectionSheet conversation={asked()?.what === 'section' ? about() : undefined} onClose={close} />
        <Sheet
          testTag="notifications-sheet"
          open={asked()?.what === 'notifications' && !!about()}
          title={about() ? `Notifications of ${nameOf(about() as Conversation)}` : ''}
          onDismiss={close}
        >
          <Show when={asked()?.what === 'notifications' && about()} keyed={false}>
            {(c) => <Notifications conversation={c() as Conversation} flush />}
          </Show>
        </Sheet>
      </>
    ),
  }
}

/** Of what the person is told. In a sheet the rows go to its sides. */
export function Notifications(props: { conversation: Conversation; flush?: boolean }) {
  const c = () => props.conversation
  const now = () => c().level ?? 'default'
  /** Of a direct message one is told by default, unless it is of nothing at all. */
  const byDefault = () => (c().kind === 'direct' && usual() === 'mentions' ? 'all' : usual())
  const set = (level: string) =>
    act(() => call('conversation::notify', { conversation: c().id, level: levelOf(level) }))
  return (
    <Column>
      <For each={levels(byDefault())}>
        {({ value, label }) => (
          <ListRow
            testTag={`level-${value}`}
            title={label}
            selected={!props.flush && now() === value}
            padding={props.flush ? FLUSH : [0, 16]}
            onPress={() => void set(value)}
            trailing={<Icon visible={now() === value} name="check" size={18} />}
          />
        )}
      </For>
      <Column padding={props.flush ? [4, 0, 12, 0] : [4, 16]}>
        <Switch
          testTag="mute"
          label="Mute"
          a11yLabel="Mute"
          checked={c().muted}
          onChange={(muted) => void act(() => call('conversation::mute', { conversation: c().id, muted }))}
        />
        <Text role="small" tone="muted">
          No notices and no count, unless somebody names you.
        </Text>
      </Column>
    </Column>
  )
}

function SectionSheet(props: { conversation: Conversation | undefined; onClose: () => void }) {
  const [making, setMaking] = createSignal(false)
  const close = () => {
    setMaking(false)
    props.onClose()
  }
  /** Where it stands. A star goes before a section. */
  const at = (c: Conversation) => (c.starred ? null : sections().some((s) => s.id === c.section) ? c.section : 'none')
  const move = async (c: Conversation, to: string) => {
    const change = to === 'none' ? { take: [c.id] } : { id: to, add: [c.id] }
    if (at(c) === to || (await act(() => call('section::set', change)))) close()
  }
  const Place = (row: { of: Conversation; id: string; icon: 'folder' | 'hash' | 'message-circle'; title: string }) => (
    <ListRow
      testTag={`to-${row.id}`}
      padding={FLUSH}
      icon={row.icon}
      title={row.title}
      onPress={() => void move(row.of, row.id)}
      trailing={<Icon visible={at(row.of) === row.id} name="check" size={18} />}
    />
  )
  return (
    <Sheet
      testTag="section-sheet"
      open={!!props.conversation}
      title={making() ? 'New section' : props.conversation ? `Move ${nameOf(props.conversation)} to` : ''}
      onDismiss={close}
    >
      <Show when={props.conversation} keyed={false}>
        {(c) => (
          <Show
            when={!making()}
            fallback={
              <SectionName
                label="Create"
                onSave={(name) => call('section::set', { name, add: [c().id] })}
                onDone={close}
              />
            }
          >
            <Column>
              <For each={sections()}>{(s) => <Place of={c()} id={s.id} icon="folder" title={s.name} />}</For>
              <Place
                of={c()}
                id="none"
                icon={c().kind === 'direct' ? 'message-circle' : 'hash'}
                title={c().kind === 'direct' ? 'Direct messages' : 'Channels'}
              />
              <ListRow
                testTag="new-section"
                padding={FLUSH}
                icon="folder-plus"
                title="New section…"
                onPress={() => setMaking(true)}
              />
            </Column>
          </Show>
        )}
      </Show>
    </Sheet>
  )
}

/** The name of a section: of a new one, or another for one there is. */
function SectionName(props: {
  label: string
  name?: string
  onSave: (name: string) => Promise<unknown>
  onDone: () => void
}) {
  const [name, setName] = createSignal(props.name ?? '')
  const [busy, setBusy] = createSignal(false)
  const save = async () => {
    if (busy() || !name().trim()) return
    setBusy(true)
    const saved = await act(() => props.onSave(name().trim()))
    setBusy(false)
    if (saved) props.onDone()
  }
  return (
    <Column gap={14} padding={[0, 0, 12, 0]}>
      <TextField
        testTag="section-name"
        label="Name"
        autofocus
        imeAction="done"
        value={name()}
        onChange={setName}
        onSubmit={() => void save()}
      />
      <Text role="small" tone="muted">
        A part of your own list. Only you see it.
      </Text>
      <Button
        testTag="save-section"
        kind="primary"
        alignSelf="start"
        loading={busy()}
        enabled={!busy() && name().trim() !== ''}
        onPress={() => void save()}
      >
        {props.label}
      </Button>
    </Column>
  )
}

/** What can be done with a section of the person's own, held in the list. */
export function useSectionMenu(): { show: (id: string) => Promise<void>; sheet: () => JSX.Element } {
  const [renaming, rename] = createSignal<Section | null>(null)
  return {
    show: async (id) => {
      const all = sections()
      const at = all.findIndex((s) => s.id === id)
      if (at < 0) return
      const s = all[at]
      const place = (to: number) => () => call('section::set', { id, place: to })
      const actions = [
        { label: 'Rename…', icon: 'pencil' as const, run: () => rename(s) },
        ...(at > 0 ? [{ label: 'Move up', icon: 'arrow-up' as const, run: place(at - 1) }] : []),
        ...(at < all.length - 1 ? [{ label: 'Move down', icon: 'arrow-down' as const, run: place(at + 1) }] : []),
        {
          label: 'Delete',
          icon: 'trash-2' as const,
          destructive: true,
          hint: 'Its conversations stay',
          run: () => call('section::remove', { id }),
        },
      ]
      const which = await iii.ui.actionMenu(null, {
        title: s.name,
        actions: actions.map(({ run: _, ...a }) => a),
      })
      if (which >= 0) await act(async () => actions[which].run())
    },
    sheet: () => (
      <Sheet testTag="rename-sheet" open={renaming() !== null} title="Rename section" onDismiss={() => rename(null)}>
        <Show when={renaming()} keyed>
          {(s: Section) => (
            <SectionName
              label="Save"
              name={s.name}
              onSave={(name) => call('section::set', { id: s.id, name })}
              onDone={() => rename(null)}
            />
          )}
        </Show>
      </Sheet>
    ),
  }
}
