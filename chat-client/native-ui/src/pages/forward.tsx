/** The page to pass a message on: to whom, and what to say about it. */
import {
  Avatar,
  Button,
  Card,
  Column,
  createMemo,
  createSignal,
  For,
  Icon,
  iii,
  ListRow,
  Page,
  Row,
  Scroll,
  Show,
  StatusPanel,
  Text,
  TextField,
  Timestamp,
  usePage,
} from '@iii-dev/native-ui'
import { MOST, matches, type Place, places } from '../../../ui/src/places'
import type { Forwarded, Message } from '../api'
import { act, call } from '../api'
import { openConversation } from '../links'
import { named } from '../names'
import { LEAD, Section, Tile } from '../parts'
import { fromOf } from '../rows'
import { conversation, conversations, openWith, people } from '../state'
import { newId } from '../uuid'

/** What is passed on. It is not in the page's parameters: the app may keep those, and the words may be private. */
const [subject, setSubject] = createSignal<Message | null>(null)

export function forwardMessage(message: Message): void {
  setSubject(message)
  void iii.nav.push('forward')
}

const LISTED = 40

const under = (p: Place) => {
  if (p.kind === 'direct') return p.person?.me ? 'You' : null
  if (p.note) return p.note
  const count = conversation(p.to)?.people.length ?? 0
  return count === 1 ? '1 person' : `${count} people`
}

export function ForwardPage() {
  const page = usePage()
  const m = subject()
  const id = newId()
  const [note, setNote] = createSignal('')
  const [query, setQuery] = createSignal('')
  const [chosen, setChosen] = createSignal<readonly string[]>([])
  const [busy, setBusy] = createSignal(false)
  const all = createMemo(() => places(conversations(), people()))
  const has = (p: Place) => chosen().includes(p.to)
  /** Those chosen stand first, in the order they were chosen in. */
  const listed = () => {
    const first = chosen().flatMap((to) => all().find((p) => p.to === to) ?? [])
    const rest = all().filter((p) => !has(p) && (!query().trim() || matches(p, query())))
    return [...first, ...rest].slice(0, LISTED)
  }
  const from = () => conversation(m?.conversation ?? null)
  const secret = () => !!from() && from()?.kind !== 'open'
  const warn = () => secret() && all().some((p) => p.open && has(p))
  const toggle = (p: Place) => {
    if (has(p)) setChosen(chosen().filter((to) => to !== p.to))
    else if (chosen().length >= MOST) iii.ui.toast('Five at most.')
    else setChosen([...chosen(), p.to])
  }
  const send = async () => {
    if (!m || busy() || chosen().length === 0) return
    setBusy(true)
    await act(async () => {
      const { failed } = await call<Forwarded>(
        'message::forward',
        { message: m.id, to: [...chosen()], note: note().trim(), anyway: warn(), id },
        120_000,
      )
      if (failed.length === 0) {
        void told()
        page.pop()
        return
      }
      // Only those are left to try.
      const missed = failed.map((f) => all().find((p) => p.to === f.to)?.title ?? f.to)
      setChosen(failed.map((f) => f.to))
      iii.ui.toast(`Not sent to ${missed.join(', ')}: ${failed[0].error}`, 'error')
    })
    setBusy(false)
  }
  /** Where it went, with the way there when it is one place. */
  const told = async () => {
    const to = chosen().flatMap((one) => all().find((p) => p.to === one) ?? [])
    const names = to.map((p) => (p.person || p.kind === 'direct' ? p.title : `#${p.title}`))
    const words = `Forwarded to ${names.length > 1 ? `${names.slice(0, -1).join(', ')} and ${names[names.length - 1]}` : names[0]}`
    if (to.length > 1) iii.ui.toast(words, 'success')
    else if (await iii.ui.toast(words, { action: 'Open', kind: 'success' })) {
      const there = conversation(to[0].to)
      if (there) openConversation(there.id)
      else if (to[0].person && (await openWith([to[0].person.name]))) iii.nav.popToRoot()
    }
  }
  /** Where it was said first, for who passes on what was passed on. */
  const where = () => {
    if (m?.forward) return fromOf(m.forward)
    const c = from()
    if (!c) return 'from a private conversation'
    if (c.kind === 'direct') return 'in a direct message'
    return c.kind === 'open' ? `from #${c.title}` : `from #${c.title}, private`
  }
  const words = () => {
    if (!m) return ''
    return named(m.forward?.text ?? m.text) || m.files.map((f) => f.name).join(', ')
  }
  return (
    <Page
      testTag="forward"
      title="Forward message"
      bottom={
        <Column gap={8} padding={[8, 12]}>
          <Show when={warn()}>
            <StatusPanel
              testTag="everyone-reads"
              variant="warn"
              icon="triangle-alert"
              headline="Everyone on the team will be able to read this message."
            />
          </Show>
          <Button
            testTag="forward-send"
            kind="primary"
            alignSelf="start"
            enabled={!!m && chosen().length > 0 && !busy()}
            loading={busy()}
            onPress={() => void send()}
          >
            {warn() ? 'Forward anyway' : 'Forward'}
          </Button>
        </Column>
      }
    >
      <Scroll weight={1}>
        <Column>
          <Column gap={12} padding={[12, 12, 0, 12]}>
            <Card gap={6} padding={[10, 12]}>
              <Row gap={8} align="center">
                <Avatar name={(m?.forward?.person ?? m?.person)?.display_name ?? ''} size={20} />
                <Text role="smallStrong" maxLines={1}>
                  {(m?.forward?.person ?? m?.person)?.display_name ?? ''}
                </Text>
                <Text testTag="forward-from" role="small" tone="faint" weight={1} maxLines={1}>
                  {where()}
                </Text>
                <Timestamp at={m?.forward?.at ?? m?.at ?? null} style="time" role="small" tone="faint" />
              </Row>
              <Text maxLines={3}>{words()}</Text>
            </Card>
            <Row>
              <TextField
                testTag="forward-note"
                weight={1}
                placeholder="Add a note (optional)"
                value={note()}
                onChange={setNote}
              />
            </Row>
          </Column>
          <Section>Send to</Section>
          <Row padding={[4, 12, 8, 12]}>
            <TextField
              testTag="forward-find"
              weight={1}
              clearable
              leadingIcon="search"
              placeholder="Find people and channels"
              value={query()}
              onChange={setQuery}
            />
          </Row>
          <For each={listed()}>
            {(p) => (
              <ListRow
                testTag={`to-${p.to}`}
                title={p.title}
                subtitle={under(p)}
                selected={has(p)}
                onPress={() => toggle(p)}
                leading={
                  p.person ? (
                    <Avatar name={p.title} size={LEAD} />
                  ) : (
                    <Tile icon={p.kind === 'open' ? 'hash' : p.kind === 'private' ? 'lock' : 'users'} />
                  )
                }
                trailing={<Icon visible={has(p)} name="check" size={18} />}
              />
            )}
          </For>
          <Show when={listed().length === 0}>
            <Text role="small" tone="muted" padding={[8, 16]}>
              Nobody and no channel of yours is called that.
            </Text>
          </Show>
        </Column>
      </Scroll>
    </Page>
  )
}
