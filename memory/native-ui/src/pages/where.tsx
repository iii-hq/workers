/** Where its text goes: what is wrong with that in one line, who gets it, and whether it may leave the engine's computer. */

import {
  Button,
  Card,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  Icon,
  iii,
  onCleanup,
  Row,
  Sheet,
  Show,
  Switch,
  Text,
} from '@iii-dev/native-ui'
import {
  beyond,
  type Goes,
  goings,
  leaving,
  MISSED,
  modelName,
  NAMELESS,
  type Sends,
  THERE,
  told,
  wrong,
} from '../model/goes'
import { capital } from '../model/words'
import { onlyThere, readWhere, ready, sends, settings, untold, wouldSend } from '../store'
import { Busy, Heading, isWide, once } from '../ui'

const [open, setOpen] = createSignal(false)

/** Over the first page: chats teach it nothing, or memories come up by their words alone. The way to do something about it. */
export function Amiss() {
  return (
    <Show when={ready() && sends() && wrong(sends() as Sends)}>
      {(it) => (
        <>
          <Column padding={[12, 16, isWide() ? 12 : 0, 16]}>
            <Card tone="warning" testTag="amiss" onPress={() => setOpen(true)}>
              <Row gap={10} align="center">
                <Icon name="triangle-alert" size={18} tone="warning" />
                <Column weight={1}>
                  <Text role="strong" text={it().said} />
                  <Text role="small" tone="muted" maxLines={4} text={it().why} />
                </Column>
                <Icon name="chevron-right" />
              </Row>
            </Card>
          </Column>
          <Divider visible={isWide()} />
        </>
      )}
    </Show>
  )
}

/** After the rules: who gets its text, and the way to change it. */
export function Goings() {
  const line = () => {
    if (untold()) return { to: 'It can’t tell now', more: `Take it as leaving ${THERE}` }
    const s = sends()
    return s && goings(s)
  }
  return (
    <Show when={line()}>
      {(line) => (
        <Column gap={8} testTag="goings">
          <Heading text="Where its text goes" />
          <Card testTag="goes" onPress={() => setOpen(true)}>
            <Row gap={12} align="center">
              <Column weight={1}>
                <Text role="strong" text={line().to} />
                <Text role="small" tone="muted" text={line().more} />
              </Column>
              <Icon name="chevron-right" />
            </Row>
          </Card>
        </Column>
      )}
    </Show>
  )
}

/** One of the two things it calls a model for, and who does it. */
function Who(props: { testTag: string; what: string; off: string; goes: Goes; missed?: boolean }) {
  const g = () => props.goes
  const who = () => {
    if (g().state === 'off') return props.off
    if (g().state !== 'ready') return 'No model does it now.'
    const model = g().model
    return [g().name ?? capital(NAMELESS), model && modelName(model)].filter(Boolean).join(', ')
  }
  const where = () => {
    if (g().state !== 'ready') return ''
    if (g().where === 'local') return `On ${THERE}`
    if (g().where === 'remote') return `It leaves ${THERE}`
    return `${g().why ? 'It can’t tell where that runs' : 'It does not say where it runs'}, so take it as leaving`
  }
  const amiss = () => {
    if (g().why) return g().why
    if (g().failed) return `The last call failed: ${g().failed}`
    return g().waits ? `Some memories still wait for it: ${g().waits}` : null
  }
  return (
    <Column gap={2} testTag={props.testTag}>
      <Text role="small" tone="muted" text={props.what} />
      <Text role="strong" text={who()} />
      <Text role="small" tone={g().where === 'local' ? 'success' : 'secondary'} visible={!!where()} text={where()} />
      <Text
        role="small"
        tone="secondary"
        visible={g().state === 'ready' && g().waiting.length > 0}
        text={`${g().waiting.join(' or ')} gets it instead once it answers again.`}
      />
      <Text role="small" tone="warning" visible={!!amiss()} text={amiss() ? told(amiss() as string) : ''} />
      <Text role="small" tone="secondary" visible={!!props.missed && g().state === 'unavailable'} text={MISSED} />
    </Column>
  )
}

/** Drawn once in the first page: it opens over it, and asks in place, for a question can't be drawn over it everywhere. */
export function WhereItGoes() {
  /** With any provider allowed; null: not known yet. */
  const [would, setWould] = createSignal<Sends | null>(null)
  const [answered, setAnswered] = createSignal(false)
  /** The person turned it off, and reads to whom it goes before any of it leaves. */
  const [wanted, setWanted] = createSignal(false)
  const asking = () => wanted() && would() !== null
  const [failed, setFailed] = createSignal('')
  // What was read with the page may be old by the time it is opened.
  createEffect(() => {
    if (open()) void readWhere()
  })
  const held = createMemo(() => open() && sends()?.only === true)
  createEffect(() => {
    if (!held()) return
    onCleanup(() => {
      setWanted(false)
      setWould(null)
      setAnswered(false)
    })
  })
  // Asked again with each reading: the question on screen says who gets it now.
  createEffect(() => {
    if (!held()) return
    sends()
    let here = true
    onCleanup(() => {
      here = false
    })
    void wouldSend().then((s) => {
      if (!here) return
      setWould(s)
      setAnswered(true)
    })
  })
  const close = () => {
    setOpen(false)
    setFailed('')
  }
  const turn = async (on: boolean) => {
    const refused = await onlyThere(on)
    setFailed(refused && `Couldn’t turn it ${on ? 'on' : 'off'}: ${refused}`)
    setWanted(false)
  }
  const line = (s: Sends) => {
    if (!s.only) return `Turn it on, and Memory uses only models on ${THERE}.`
    const to = would()
    if (to) return asking() ? leaving(to) : `Turn it off, and ${lower(leaving(to))}`
    return answered()
      ? 'Couldn’t ask whom it would go to with this off, so it stays on.'
      : 'Asking whom it would go to…'
  }
  return (
    <Sheet
      testTag="where"
      open={open() && (sends() !== null || untold() !== '')}
      title="Where its text goes"
      onDismiss={close}
    >
      <Show when={untold()}>
        {(why) => (
          <Column gap={2} padding={[4, 0, 12, 0]} testTag="untold">
            <Text role="strong" text={`It can’t tell now who gets its text, so take it as leaving ${THERE}.`} />
            <Text role="small" tone="warning" text={why()} />
          </Column>
        )}
      </Show>
      <Show when={sends()}>
        {(s) => (
          <Column gap={16} padding={[4, 0, 12, 0]}>
            <Who
              testTag="learning"
              what="New chats, with the memories and rules near them, to learn from"
              off="Nobody. It is set not to learn from chats."
              goes={s().learning}
              missed
            />
            <Who
              testTag="meaning"
              what="Every memory, and what chats ask, to compare by meaning"
              off="Nobody. It is set to go by words alone."
              goes={s().meaning}
            />
            <Divider />
            {/* A worker of before has no way to turn it. */}
            <Column gap={6} visible={settings().words} testTag="only">
              <Row gap={12} align="center">
                <Text role="strong" weight={1} text={`Only on ${THERE}`} />
                <Switch
                  testTag="only-switch"
                  a11yLabel={`Only on ${THERE}`}
                  checked={s().only && !asking()}
                  enabled={iii.env.online && (!s().only || would() !== null)}
                  onChange={(on: boolean) => {
                    if (s().only) setWanted(!on)
                    else void once('where', () => turn(on))
                  }}
                />
              </Row>
              <Text role="strong" visible={asking()} text={`Let its text leave ${THERE}?`} />
              <Text testTag="only-line" role="small" tone="secondary" text={line(s())} />
              <Row gap={8} padding={[6, 0, 0, 0]} visible={asking()} testTag="only-ask">
                <Busy testTag="let-go" kind="primary" about={`where ${line(s())}`} act={() => turn(false)}>
                  Let it leave
                </Busy>
                <Button testTag="keep" kind="ghost" small onPress={() => setWanted(false)}>
                  Keep it there
                </Button>
              </Row>
            </Column>
            <Show when={s().others[0]}>
              {(other) => <Text testTag="others" role="small" tone="warning" text={beyond(other())} />}
            </Show>
            <Text
              role="small"
              tone="muted"
              text="What a chat is told goes to that chat’s model, whatever is set here. Which models these are is chosen in the ADE’s settings, under Memory."
            />
          </Column>
        )}
      </Show>
      <Text
        testTag="only-failed"
        role="small"
        tone="warning"
        padding={[0, 0, 12, 0]}
        visible={!!failed()}
        text={failed()}
      />
    </Sheet>
  )
}

const lower = (text: string): string => text.charAt(0).toLowerCase() + text.slice(1)
