/** The person's own face, over the list: what others see of them, and what they want to be told of. */
import {
  Avatar,
  Button,
  Chip,
  Column,
  createSignal,
  For,
  type IconName,
  iii,
  type NodeRef,
  Row,
  Sheet,
  Show,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { SERVER_SEES } from '../../../ui/src/people'
import { type AboutPerson, act, call, type Moment } from '../api'
import { newIcon } from '../drawn'
import { EmojiChoice } from '../emoji-sheet'
import { listOptions, setListOptions } from '../list-options'
import { known, mine, prefs, setPrefs } from '../own'
import { dots } from '../parts'
import { online, outside } from '../state'
import { pickTime, place, usualMoments, WhenChips } from '../when'

const NEVER = "Don't clear"
/** What they write is as short as others see it. */
const MOST = 100

const SUGGESTIONS = [
  { emoji: '📅', text: 'In a meeting', after: '1 hour' },
  { emoji: '🚌', text: 'Commuting', after: '30 minutes' },
  { emoji: '🤒', text: 'Sick', after: 'Today' },
  { emoji: '🌴', text: 'On holiday', after: NEVER },
  { emoji: '🏠', text: 'Working remotely', after: 'Today' },
]

interface Draft {
  emoji: string
  text: string
  /** One of the usual moments by its name, or none of them: then `other` is it. */
  after: string | null
  other: { words: string; at: number } | null
}

/** It outlives the sheet, which goes while the person picks a time. */
const [draft, setDraft] = createSignal<Draft | null>(null)
const [sheet, setSheet] = createSignal<'status' | 'pause' | null>(null)
const change = (what: Partial<Draft>) => setDraft((now) => now && { ...now, ...what })

function setAStatus() {
  const me = mine()
  const now = me?.status
  const until = now?.until ?? null
  setDraft({
    emoji: now?.emoji ?? '',
    text: now?.text ?? '',
    after: until ? null : now ? NEVER : 'Today',
    other: until ? { words: 'As it is now', at: until } : null,
  })
  setSheet('status')
  if (me && until)
    void call<AboutPerson>('person::get', { person: me.name, ...place() }).then(
      (about) => {
        const { other } = draft() ?? {}
        if (other?.at === until && about.status_until)
          change({ other: { words: `Until ${about.status_until}`, at: until } })
      },
      () => {},
    )
}

async function pickUntil() {
  setSheet(null)
  const moment = await pickTime({
    title: 'Clear after',
    button: 'Choose',
    says: 'Your status goes away {when}.',
    purpose: 'status',
  })
  const capital = (words: string) => words.charAt(0).toUpperCase() + words.slice(1)
  if (moment) change({ after: null, other: { words: capital(moment.words), at: moment.at } })
  setSheet('status')
}

async function pause(moment: Moment | null) {
  setSheet(null)
  if (moment && (await setPrefs({ paused_until: moment.at }))) iii.ui.toast(`Notices come again ${moment.words}.`)
}

async function pickPause() {
  setSheet(null)
  void pause(
    await pickTime({
      title: 'Pause notifications',
      button: 'Pause',
      says: 'Notices come again {when}.',
      purpose: 'pause',
    }),
  )
}

/** What others see of them now, if the server tells anybody. */
function standing(): string | undefined {
  const me = mine()
  if (!online()) return 'Offline'
  if (!me || !known()) return me?.paused ? 'Paused' : undefined
  if (me.status) return `${me.status.emoji} ${me.status.text}`.trim()
  return me.paused ? 'Paused' : me.active_now ? 'Active' : 'Away'
}

type Entry = { label: string; icon: IconName; checked?: boolean; run: () => unknown }

/** What the person sets of themselves. Not on a machine that was not let in: nothing is written from it. */
function ofThemselves(): Entry[] {
  const away = !!prefs()?.away
  return [
    ...(known() ? [{ label: 'Set a status…', icon: 'message-circle' as const, run: setAStatus }] : []),
    mine()?.paused
      ? { label: 'Resume notifications', icon: 'bell', run: () => setPrefs({ paused_until: 0 }) }
      : { label: 'Pause notifications…', icon: 'moon', run: () => setSheet('pause') },
    ...(known()
      ? [
          {
            label: away ? 'Show me as active' : 'Show me as away',
            icon: 'eye-off' as const,
            run: () => setPrefs({ away: !away }),
          },
        ]
      : []),
    { label: 'Preferences', icon: 'settings', run: () => iii.nav.push('preferences') },
    { label: 'Your machines', icon: 'laptop', run: () => iii.nav.push('machines') },
  ]
}

/** What the list shows, and in which order. It holds on this device. */
function ofTheList(): Entry[] {
  const { show, sort } = listOptions()
  return [
    {
      label: 'Unread only',
      icon: 'inbox',
      checked: show === 'unread',
      run: () => setListOptions({ show: show === 'unread' ? 'all' : 'unread' }),
    },
    { label: 'Recent first', icon: 'clock', checked: sort === 'recent', run: () => setListOptions({ sort: 'recent' }) },
    { label: 'By name', icon: 'case-sensitive', checked: sort === 'name', run: () => setListOptions({ sort: 'name' }) },
  ]
}

/** Behind the name of the chat: what others see of the person, what they want to be told of, and how their list is. */
async function openOwn(anchor: NodeRef | undefined) {
  const me = mine()
  const until = me?.paused
    ? await call<AboutPerson>('person::get', { person: me.name, ...place() }).then(
        (about) => about.paused_until,
        () => null,
      )
    : null
  const entries = [...(outside() ? [] : ofThemselves()), ...ofTheList()]
  const which = await iii.ui.actionMenu(anchor ?? null, {
    title: me?.display_name,
    subtitle: dots(standing(), until && `No notices until ${until}`) || undefined,
    actions: entries.map(({ run: _, ...entry }) => entry),
  })
  void entries[which]?.run()
}

let tile: NodeRef | undefined
export const own = () => void openOwn(tile)

/** The chat's own tile: a press opens what the person sets, as does one on the title beside it where that takes one. */
export const OwnTile = (props: { visible: boolean }) => (
  <Avatar
    testTag="me"
    ref={(node) => {
      tile = node
    }}
    visible={props.visible}
    name=""
    a11yLabel="You, and your list"
    icon="message-square"
    hue="teal"
    shape="rounded"
    size={28}
    alignSelf="center"
    onPress={own}
  />
)

export const OwnSheets = () => (
  <>
    <Sheet testTag="status-sheet" open={sheet() === 'status'} title="Set a status" onDismiss={() => setSheet(null)}>
      <Show when={sheet() === 'status' && draft() !== null}>
        <StatusForm />
      </Show>
    </Sheet>
    <Sheet
      testTag="pause-sheet"
      open={sheet() === 'pause'}
      title="Pause notifications"
      onDismiss={() => setSheet(null)}
    >
      <Show when={sheet() === 'pause'}>
        <Column gap={12}>
          <Text role="small" tone="muted">
            {known() ? 'No notices until then. Others see a small moon beside your name.' : 'No notices until then.'}
          </Text>
          <WhenChips purpose="pause" onChoose={(moment) => void pause(moment)} onPick={() => void pickPause()} />
        </Column>
      </Show>
    </Sheet>
  </>
)

function StatusForm() {
  const moments = usualMoments(() => 'status')
  const [choosing, setChoosing] = createSignal(false)
  const [busy, setBusy] = createSignal(false)
  const now = () => draft() as Draft
  const save = async (status: { emoji: string; text: string }) => {
    if (busy()) return
    const some = status.emoji !== '' || status.text !== ''
    const { after, other } = now()
    const until = after === null ? other?.at : moments()?.choices.find((c) => c.label === after)?.moment?.at
    setBusy(true)
    const kept = await act(() => call('person::set-status', { ...status, ...(some && until ? { until } : {}) }))
    setBusy(false)
    if (kept) setSheet(null)
  }
  return (
    <Show
      when={!choosing()}
      fallback={
        <EmojiForm
          onPick={(emoji) => {
            if (emoji) change({ emoji })
            setChoosing(false)
          }}
        />
      }
    >
      <Column gap={14} padding={[0, 0, 16, 0]}>
        <Row gap={8} align="center">
          <Button
            testTag="status-emoji"
            a11yLabel="Emoji of the status"
            icon={now().emoji ? null : newIcon('smile', 'heart')}
            text={now().emoji}
            onPress={() => setChoosing(true)}
          />
          <TextField
            testTag="status-text"
            weight={1}
            clearable
            placeholder="What are you doing?"
            value={now().text}
            onChange={(text) => change({ text: [...text].slice(0, MOST).join('') })}
          />
        </Row>
        <Row wrap gap={8}>
          <For each={SUGGESTIONS}>
            {(s) => (
              <Chip
                testTag={`suggest ${s.text}`}
                text={`${s.emoji} ${s.text}`}
                selected={now().emoji === s.emoji && now().text === s.text}
                onPress={() => change(s)}
              />
            )}
          </For>
        </Row>
        <Column gap={8}>
          <Text role="smallStrong" tone="muted">
            Clear after
          </Text>
          <Row wrap gap={8}>
            <For each={moments()?.choices ?? []}>
              {(c) => (
                <Chip
                  testTag={`when ${c.label}`}
                  text={c.label}
                  selected={now().after === c.label}
                  onPress={() => change({ after: c.label })}
                />
              )}
            </For>
            <Show when={now().other} keyed={false}>
              {(other) => (
                <Chip
                  testTag="when-other"
                  text={other().words}
                  selected={now().after === null}
                  onPress={() => change({ after: null })}
                />
              )}
            </Show>
            <Chip testTag="when-pick" text="Pick a time…" onPress={() => void pickUntil()} />
          </Row>
        </Column>
        <Text role="small" tone="muted">
          {SERVER_SEES}
        </Text>
        <Row gap={8}>
          <Button
            testTag="save-status"
            kind="primary"
            loading={busy()}
            enabled={!busy() && moments() !== null && (now().emoji !== '' || now().text.trim() !== '')}
            onPress={() => void save({ emoji: now().emoji, text: now().text.trim() })}
          >
            Save
          </Button>
          <Button
            testTag="clear-status"
            kind="ghost"
            visible={!!mine()?.status}
            enabled={!busy()}
            onPress={() => void save({ emoji: '', text: '' })}
          >
            Clear status
          </Button>
        </Row>
      </Column>
    </Show>
  )
}

const EmojiForm = (props: { onPick: (emoji: string | null) => void }) => (
  <Column>
    <Row padding={[0, 0, 8, 0]}>
      <Button testTag="emoji-back" small kind="ghost" icon="chevron-left" onPress={() => props.onPick(null)}>
        Back
      </Button>
    </Row>
    <EmojiChoice each="emoji" onPick={props.onPick} />
  </Column>
)
