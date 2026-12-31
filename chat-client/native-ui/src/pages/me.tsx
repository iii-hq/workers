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
import { findEmoji } from '../../../ui/src/emoji'
import { SERVER_SEES } from '../../../ui/src/people'
import { type AboutPerson, act, call, type Moment } from '../api'
import { known, mine, prefs, setPrefs } from '../own'
import { pickTime, place, usualMoments, WhenChips } from '../when'

const NEVER = "Don't clear"
/** What they write is as short as others see it. */
const MOST = 100
/** As many as fit in a sheet; the others are found by their words. */
const SHOWN = 36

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
  if (!me || !known()) return me?.paused ? 'Paused' : undefined
  if (me.status) return `${me.status.emoji} ${me.status.text}`.trim()
  return me.paused ? 'Paused' : me.active_now ? 'Active' : 'Away'
}

export function OwnFace(props: { visible: boolean }) {
  let face: NodeRef | undefined
  const open = async () => {
    const away = !!prefs()?.away
    const entries: [string, IconName, () => unknown][] = []
    if (known()) entries.push(['Set a status…', 'message-circle', setAStatus])
    entries.push(
      mine()?.paused
        ? ['Resume notifications', 'bell', () => setPrefs({ paused_until: 0 })]
        : ['Pause notifications…', 'moon', () => setSheet('pause')],
    )
    if (known())
      entries.push([away ? 'Show me as active' : 'Show me as away', 'eye-off', () => setPrefs({ away: !away })])
    entries.push(['Preferences', 'settings', () => iii.nav.push('preferences')])
    entries.push(['Your machines', 'laptop', () => iii.nav.push('machines')])
    const which = await iii.ui.actionMenu(face ?? null, {
      title: mine()?.display_name,
      subtitle: standing(),
      actions: entries.map(([label, icon]) => ({ label, icon })),
    })
    void entries[which]?.[2]()
  }
  return (
    <Avatar
      testTag="me"
      ref={(node) => {
        face = node
      }}
      visible={props.visible}
      name={mine()?.display_name ?? ''}
      status={known() && mine()?.active_now ? 'ok' : null}
      size={28}
      alignSelf="center"
      onPress={() => void open()}
    />
  )
}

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
            icon={now().emoji ? null : 'heart'}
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

function EmojiForm(props: { onPick: (emoji: string | null) => void }) {
  const [query, setQuery] = createSignal('')
  const found = () => findEmoji(query().trim()).slice(0, SHOWN)
  return (
    <Column gap={12} padding={[0, 0, 16, 0]}>
      <Row gap={8} align="center">
        <TextField
          testTag="find-emoji"
          weight={1}
          clearable
          leadingIcon="search"
          autocorrect={false}
          placeholder="Search emoji"
          value={query()}
          onChange={setQuery}
        />
        <Button testTag="emoji-back" kind="ghost" onPress={() => props.onPick(null)}>
          Back
        </Button>
      </Row>
      <Row wrap gap={8}>
        <For each={found()}>
          {({ emoji }) => (
            <Button testTag={`emoji ${emoji}`} onPress={() => props.onPick(emoji)}>
              {emoji}
            </Button>
          )}
        </For>
      </Row>
      <Text visible={found().length === 0} role="small" tone="muted" text={`No emoji for “${query().trim()}”`} />
    </Column>
  )
}
