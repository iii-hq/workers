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
  Page,
  Row,
  Scroll,
  Show,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import type { Ask, Machine } from '../api'
import { act, call } from '../api'
import { keptRecovery, machines, readLists, status, waiting } from '../state'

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
      <Button
        testTag="approve"
        kind="primary"
        enabled={!busy()}
        onPress={() => void run(() => call('machine::approve', { id: p.ask.id, code: p.ask.code }))}
      >
        The code is the same, let it in
      </Button>
      <Button testTag="dismiss" enabled={!busy()} onPress={() => void dismiss(p.ask)}>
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
            Machines that read and write as you
          </Text>
          <For each={real()}>
            {(m) => (
              <Row gap={10} align="center">
                <Column weight={1} gap={2}>
                  <Text role="strong">{m.name}</Text>
                  <Show
                    when={!m.this}
                    fallback={
                      <Text role="micro" tone="muted">
                        The machine this app is connected to
                      </Text>
                    }
                  >
                    <Timestamp at={m.added_at} style="date" role="micro" tone="muted" />
                  </Show>
                </Column>
                <Badge visible={fresh().includes(m.id)} variant="accent" text="new" />
                <IconButton
                  testTag={`remove-${m.id}`}
                  visible={!m.this}
                  icon="trash-2"
                  label={`Remove ${m.name}`}
                  enabled={!busy()}
                  onPress={() => void remove(m)}
                />
              </Row>
            )}
          </For>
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
                  The only way back to your private messages if you lose all your machines. Save it where you keep your
                  passwords:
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
          <Text role="small" tone="muted">
            To add another machine or make a new recovery code, open Team chat in the ADE.
          </Text>
        </Column>
      </Scroll>
    </Page>
  )
}
