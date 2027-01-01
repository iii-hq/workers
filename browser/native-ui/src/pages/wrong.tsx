/** What went wrong on a page since it was opened (Phone-Wrong), each thing once, and who can fix it. */

import {
  Button,
  Card,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  For,
  Icon,
  IconButton,
  ListRow,
  on,
  Row,
  Scroll,
  Segmented,
  Sheet,
  Show,
  Text,
} from '@iii-dev/native-ui'
import { browser, type Wrong } from '../api'
import { ask, asking, askWords } from '../chat'
import { readable } from '../format'
import { inOrder, type OpenTab, sessionOf } from '../state'
import { counted, detailed, said, toFix } from '../wrong'
import { When } from './dock'

/** More rows than these scroll on their own, so that the button under them stays near. */
const ROWS = 5

export function WrongSheet(props: {
  tab: OpenTab
  open: boolean
  onClose: () => void
  /** To the page's console or its network, all of it. */
  onAll: (page: 'console' | 'network') => void
}) {
  const tab = props.tab
  const [rows, setRows] = createSignal<readonly Wrong[] | null>(null)
  const [failed, setFailed] = createSignal<string | null>(null)
  const [all, setAll] = createSignal(false)
  /** The row that is open, and what is behind it. */
  const [shown, setShown] = createSignal<{ id: number; text: string } | null>(null)
  const told = () => sessionOf(tab.id)?.wrong ?? 0
  let reads = 0
  let openings = 0
  const details = inOrder()

  createEffect(
    on([() => props.open, told, tab.url], ([open], before) => {
      if (!open) return
      if (!before?.[0]) {
        openings++
        setFailed(null)
        setRows(null)
        setShown(null)
        setAll(false)
      }
      const read = ++reads
      browser.wrong(tab.id).then(
        (list) => {
          if (read !== reads) return
          setFailed(null)
          setRows(list)
        },
        (err) => {
          if (read === reads) setFailed(readable(err))
        },
      )
    }),
  )

  // A row per thing, not per time it happened.
  const ids = createMemo(() => (rows() ?? []).map((w) => w.id), undefined, {
    equals: (a, b) => a.length === b.length && a.every((id, i) => id === b[i]),
  })
  const byId = createMemo(() => new Map((rows() ?? []).map((w) => [w.id, w])))
  /** The worker gives the last fifty; how many there are it says too. */
  const count = () => {
    const n = rows()?.length ?? 0
    return n ? Math.max(n, told()) : 0
  }

  const toggle = async (w: Wrong) => {
    if (shown()?.id === w.id) {
      setShown(null)
      return
    }
    setShown({ id: w.id, text: 'Reading…' })
    const isNew = details()
    let text: string
    try {
      text = detailed(w, await browser.wrongDetail(tab.id, w.id), tab.url())
    } catch (err) {
      text = readable(err)
    }
    if (isNew() && shown()?.id === w.id) setShown({ id: w.id, text })
  }

  const fix = async () => {
    const mine = openings
    // The person may have put it away and opened it again by the time the Chat is there.
    if ((await ask(tab.id, toFix(tab.url(), tab.id, rows() ?? [], count()))) && mine === openings) props.onClose()
  }

  const list = () => (
    <Column testTag="wrong-rows">
      <For each={ids()}>
        {(id) => {
          const w = createMemo<Wrong>((before) => byId().get(id) ?? (before as Wrong), byId().get(id) as Wrong)
          const words = createMemo(() => said(w()))
          return (
            <Column>
              <Divider />
              <Row gap={12} align="start" padding={[12, 0]}>
                <Icon name="circle-alert" size={20} tone="danger" />
                <Column weight={1} gap={2}>
                  <Text
                    testTag={`wrong:${id}`}
                    width={-1}
                    role="strong"
                    maxLines={2}
                    text={words().title}
                    onPress={() => void toggle(w())}
                  />
                  <Show when={words().sub}>
                    {(sub: () => string) => (
                      <Text
                        testTag={`wrong-sub:${id}`}
                        width={-1}
                        role="small"
                        tone="muted"
                        maxLines={3}
                        text={sub()}
                        onPress={() => void toggle(w())}
                      />
                    )}
                  </Show>
                </Column>
                <When at={w().last} />
              </Row>
              <Show when={shown()?.id === id}>
                <Column padding={[0, 0, 12, 32]}>
                  <Card>
                    <Text testTag="wrong-detail" role="codeSmall" selectable text={shown()?.text ?? ''} />
                  </Card>
                </Column>
              </Show>
            </Column>
          )
        }}
      </For>
    </Column>
  )

  return (
    <Sheet testTag="wrong" open={props.open} onDismiss={props.onClose}>
      <Column gap={12} padding={[4, 0, 16, 0]}>
        <Row gap={8}>
          <Text
            testTag="wrong-title"
            weight={1}
            role="heading"
            maxLines={2}
            text={all() ? 'All of it' : rows() ? counted(count()) : 'What went wrong'}
          />
          <Segmented
            testTag="wrong-which"
            width={132}
            compact
            options={['Wrong', 'All']}
            selected={all() ? 1 : 0}
            onSelect={(i: number) => setAll(i === 1)}
          />
          <IconButton testTag="wrong-close" icon="x" label="Close" onPress={props.onClose} />
        </Row>
        <Show
          when={!all()}
          fallback={
            <Card gap={0} padding={[1, 0]}>
              <ListRow
                testTag="all-console"
                icon="terminal"
                title="What the page wrote"
                subtitle="Its console, line by line"
                chevron
                onPress={() => props.onAll('console')}
              />
              <Divider />
              <ListRow
                testTag="all-network"
                icon="network"
                title="What the page asked for"
                subtitle="Every request, and its answer"
                chevron
                onPress={() => props.onAll('network')}
              />
            </Card>
          }
        >
          <Show when={failed()}>
            {(why: () => string) => <Text testTag="wrong-failed" tone="danger" text={why()} />}
          </Show>
          <Show when={ids().length > ROWS} fallback={list()}>
            <Scroll height={360}>{list()}</Scroll>
          </Show>
          <Show when={count() > 0}>
            <Button testTag="wrong-ask" kind="primary" width={-1} loading={asking()} onPress={() => void fix()}>
              {askWords(tab.id, 'fix it')}
            </Button>
          </Show>
        </Show>
      </Column>
    </Sheet>
  )
}
