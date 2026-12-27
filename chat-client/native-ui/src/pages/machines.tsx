import { Button, Card, Column, createSignal, For, IconButton, iii, Page, Row, Scroll, Show, Text, Timestamp } from '@iii-dev/native-ui'
import { act, call } from '../api'
import type { Ask, Machine } from '../api'
import { machines, readLists, waiting } from '../state'

export function MachinesPage() {
  const [busy, setBusy] = createSignal(false)
  const run = async (what: () => Promise<unknown>) => {
    setBusy(true)
    await act(what)
    await readLists()
    setBusy(false)
  }
  const real = () => machines().filter((m) => !m.recovery)
  const remove = async (m: Machine) => {
    const yes = await iii.ui.confirm({
      title: `Remove ${m.name}?`,
      message: 'It is signed out of the chat, and deletes what it kept the next time it connects. New messages are locked with a key it does not have.',
      confirm: 'Remove machine',
      destructive: true,
    })
    if (yes) await run(() => call('machine::remove', { id: m.id }))
  }
  const Asking = (p: { ask: Ask }) => (
    <Card testTag={`ask-${p.ask.id}`} tone="attention" gap={12}>
      <Text>{p.ask.name} asks to open your chat. Let it in only if it is yours and shows this same code:</Text>
      <Text testTag="ask-code" role="display">
        {p.ask.code}
      </Text>
      <Button testTag="approve" kind="primary" enabled={!busy()} onPress={() => void run(() => call('machine::approve', { id: p.ask.id, code: p.ask.code }))}>
        The code is the same, let it in
      </Button>
      <Button testTag="dismiss" enabled={!busy()} onPress={() => void run(() => call('machine::dismiss', { id: p.ask.id }))}>
        Not mine
      </Button>
    </Card>
  )
  return (
    <Page testTag="machines-page" title="Your machines">
      <Scroll weight={1}>
        <Column gap={16} padding={[16, 20]}>
          <For each={waiting()}>{(ask) => <Asking ask={ask} />}</For>
          <Text role="smallStrong" tone="secondary">
            They read and write as you
          </Text>
          <For each={real()}>
            {(m) => (
              <Row gap={10} align="center">
                <Column weight={1} gap={2}>
                  <Text role="strong">{m.name}</Text>
                  <Show when={!m.this} fallback={<Text role="micro" tone="muted">The machine this app is connected to</Text>}>
                    <Timestamp at={m.added_at} style="date" role="micro" tone="muted" />
                  </Show>
                </Column>
                <IconButton testTag={`remove-${m.id}`} visible={!m.this} icon="trash-2" label={`Remove ${m.name}`} enabled={!busy()} onPress={() => void remove(m)} />
              </Row>
            )}
          </For>
          <Text role="small" tone="muted">
            To add another machine or make a new recovery code, open Team chat in the ADE.
          </Text>
        </Column>
      </Scroll>
    </Page>
  )
}
