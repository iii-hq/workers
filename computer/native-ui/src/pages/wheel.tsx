/** At the wheel, on a phone held upright (D13). */
import {
  Button,
  Column,
  createSignal,
  Divider,
  IconButton,
  iii,
  type JsonObject,
  Page,
  type PageRef,
  Row,
  Show,
  Text,
  usePage,
} from '@iii-dev/native-ui'
import { ChordRow, Driven, KeyRow, NotYours, TypeField, useWheel } from '../drive'
import type { Session } from '../model/api'
import { nameOf, session, sessions } from '../store'
import { More, useBusy, Waiting } from '../ui'
import { Gone } from './gone'

export function WheelPage(props: { params: JsonObject }) {
  const of = () => session(String(props.params.session ?? ''))
  return (
    <Show
      when={sessions()}
      fallback={
        <Page title="Computer">
          <Waiting />
        </Page>
      }
    >
      <Show when={of()} fallback={<Gone />}>
        {(s: () => Session) => <AtTheWheel of={s()} />}
      </Show>
    </Show>
  )
}

function AtTheWheel(props: { of: Session }) {
  const page: PageRef = usePage()
  const wheel = useWheel(() => props.of)
  const [near, setNear] = createSignal(true)
  const [busy, once] = useBusy()
  return (
    <Page
      title={wheel.mine() ? 'You have the wheel' : nameOf(props.of)}
      subtitle={
        wheel.mine() ? `${nameOf(props.of)}, ${wheel.said()}` : wheel.lost() ? 'Only watching' : 'Taking the wheel'
      }
      actions={
        <>
          <IconButton
            testTag="sideways"
            icon="maximize-2"
            label="Only the screen, sideways"
            onPress={() => void iii.nav.push('sideways', { session: props.of.session })}
          />
          <More of={props.of} />
        </>
      }
      bottom={
        <Column gap={10} padding={[10, 16, 12, 16]}>
          <NotYours of={props.of} wheel={wheel} />
          <KeyRow of={props.of} enabled={wheel.mine()} />
          <ChordRow of={props.of} enabled={wheel.mine()} />
          <TypeField of={props.of} enabled={wheel.mine()} />
          <Button
            testTag="give-back"
            kind="primary"
            width={-1}
            loading={busy()}
            onPress={() =>
              void once(async () => {
                await wheel.back()
                iii.nav.pop(page)
              })
            }
          >
            Give it back
          </Button>
        </Column>
      }
    >
      <Column weight={1}>
        <Driven of={props.of} mine={wheel.mine()} near={near()} weight={1} onNear={setNear} />
        <Row gap={8} padding={[4, 16]} align="center">
          <Text role="small" tone="muted" weight={1} testTag="how">
            {near() ? 'A tap clicks. A drag moves the picture.' : 'A tap clicks. A drag scrolls.'}
          </Text>
          <Button testTag="near" kind="ghost" small onPress={() => setNear(!near())}>
            {near() ? 'Whole screen' : 'Larger'}
          </Button>
        </Row>
        <Divider />
      </Column>
    </Page>
  )
}
