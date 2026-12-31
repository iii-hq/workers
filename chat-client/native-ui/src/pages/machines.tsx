import {
  Badge,
  Button,
  Card,
  Column,
  createEffect,
  createSignal,
  For,
  IconButton,
  iii,
  ListRow,
  Page,
  Row,
  Scroll,
  Show,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import type { Ask, Machine } from '../api'
import { act, call } from '../api'
import { Section, Tile } from '../parts'
import { keptRecovery, machines, readLists, status, waiting } from '../state'

export function MachinesPage() {
  const [busy, setBusy] = createSignal(false)
  const run = async (what: () => Promise<unknown>) => {
    if (busy()) return
    setBusy(true)
    await act(what)
    await readLists()
    setBusy(false)
  }
  const real = () => machines().filter((m) => !m.recovery)
  const remove = async (m: Machine) => {
    const yes = await iii.ui.confirm({
      title: `Remove ${m.name}?`,
      message:
        'It is signed out of the chat, and deletes what it kept the next time it connects. New messages are locked with a key it does not have.',
      confirm: 'Remove machine',
      destructive: true,
    })
    if (yes) await run(() => call('machine::remove', { id: m.id }))
  }
  const dismiss = async (ask: Ask) => {
    const yes = await iii.ui.confirm({
      title: `Turn ${ask.name} away?`,
      message:
        'It cannot open your chat, ask again, or start over in your name. If you did not make an invite for a machine of yours, tell an admin: somebody has one in your name.',
      confirm: 'It is not mine',
      destructive: true,
    })
    if (yes) await run(() => call('machine::dismiss', { id: ask.id }))
  }
  // Said once: whoever opens this list has seen them, and here they stay marked until it is closed.
  const [fresh, setFresh] = createSignal<readonly string[]>([])
  createEffect(() => {
    const news = machines()
      .filter((m) => m.new)
      .map((m) => m.id)
    if (news.length === 0) return
    setFresh((seen) => [...new Set([...seen, ...news])])
    void call('machine::seen').catch(() => {})
  })
  const [code, setCode] = createSignal<string | null>(null)
  const codeOpen = () => !!status()?.code_not_kept
  createEffect(() => {
    if (!codeOpen()) setCode(null)
    else
      void call<{ recovery_code: string | null }>('recovery::pending').then(
        (p) => setCode(p.recovery_code),
        () => {},
      )
  })
  const Asking = (p: { ask: Ask }) => (
    <Card testTag={`ask-${p.ask.id}`} tone="attention" gap={12}>
      <Text>{p.ask.name} asks to open your chat. Let it in only if it is yours and shows this same code:</Text>
      <Text testTag="ask-code" role="display">
        {p.ask.code}
      </Text>
      <Row gap={8} wrap>
        <Button
          testTag="approve"
          kind="primary"
          enabled={!busy()}
          onPress={() => void run(() => call('machine::approve', { id: p.ask.id, code: p.ask.code }))}
        >
          Same code, let it in
        </Button>
        <Button testTag="dismiss" enabled={!busy()} onPress={() => void dismiss(p.ask)}>
          Not mine
        </Button>
      </Row>
    </Card>
  )
  return (
    <Page testTag="machines-page" title="Machines">
      <Scroll weight={1}>
        <Column>
          <Show when={waiting().length > 0}>
            <Column gap={8} padding={[12, 12, 0, 12]}>
              <For each={waiting()}>{(ask) => <Asking ask={ask} />}</For>
            </Column>
          </Show>
          <Section>Your machines</Section>
          <For each={real()}>
            {(m) => (
              <ListRow
                title={m.name}
                subtitle={m.this ? 'This app is connected to it' : null}
                leading={<Tile icon="laptop" />}
                trailing={
                  <Row gap={8} align="center">
                    <Badge visible={fresh().includes(m.id)} variant="accent" text="new" />
                    <Timestamp visible={!m.this} at={m.added_at} style="date" role="small" tone="faint" />
                    <IconButton
                      testTag={`remove-${m.id}`}
                      visible={!m.this}
                      icon="trash-2"
                      label={`Remove ${m.name}`}
                      enabled={!busy()}
                      onPress={() => void remove(m)}
                    />
                  </Row>
                }
              />
            )}
          </For>
          <Column gap={16} padding={[8, 16, 20, 16]}>
            <Text role="small" tone="muted">
              Each of them reads and writes as you. To add another, or to make a new recovery code, open Team chat in
              the ADE.
            </Text>
            <Show when={codeOpen()}>
              <Card testTag="code-card" tone="attention" gap={12}>
                <Text role="strong">Recovery code</Text>
                <Show
                  when={code()}
                  fallback={
                    <Text>
                      One was made and you have not said that you saved it. It cannot be shown any more: if you do not
                      have it, make a new one in Team chat in the ADE.
                    </Text>
                  }
                >
                  <Text>
                    The only way back to your private messages if you lose all your machines. Save it where you keep
                    your passwords:
                  </Text>
                  <Text testTag="pending-code" role="code" selectable>
                    {code()}
                  </Text>
                </Show>
                <Button testTag="have-code" onPress={() => void keptRecovery()}>
                  I saved it
                </Button>
              </Card>
            </Show>
          </Column>
        </Column>
      </Scroll>
    </Page>
  )
}
