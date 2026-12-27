/** At the wheel, on a phone held upright (D13). */
import {
  Button,
  Column,
  Divider,
  IconButton,
  iii,
  type JsonObject,
  Page,
  type PageRef,
  Row,
  Show,
  Text,
  untrack,
  usePage,
} from '@iii-dev/native-ui'
import { push } from '../actions'
import { controls, fits, trackpad } from '../device'
import { ChordRow, Driven, KeyRow, KeysButton, NotYours, PadButton, TypeField, useWheel } from '../drive'
import type { Session } from '../model/api'
import { nameOf, session, sessions } from '../store'
import { isLying, isWide, More, useBusy, useMeant, useView, Waiting } from '../ui'
import { DeskPage } from './desk'
import { Gone } from './gone'
import { Sideways } from './sideways'

export function WheelPage(props: { params: JsonObject }) {
  const of = () => session(String(props.params.session ?? ''))
  const over = () => Number(props.params.over ?? 0)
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
        {(s: () => Session) => (
          <Show
            when={isWide()}
            fallback={
              <Show when={isLying()} fallback={<AtTheWheel of={s()} over={over()} />}>
                <Sideways of={s()} over={over()} inPage />
              </Show>
            }
          >
            <DeskPage open={s().session} drive over={over()} />
          </Show>
        )}
      </Show>
    </Show>
  )
}

/** What is over and under the screen: the bar, the keys, the field and the button; or the bar and the button. */
const UNDER = 380
const BARE = 150

function AtTheWheel(props: { of: Session; over: number }) {
  const page: PageRef = usePage()
  const wheel = useWheel(
    () => props.of,
    () => true,
    props.over,
  )
  const under = () => (controls() ? UNDER : BARE)
  // One in the shape of this screen fills it whole: there is nothing to go near for.
  const view = useView(
    () => props.of,
    untrack(() => !(props.of.resizable && fits())),
    { shape: () => iii.env.width / Math.max(200, iii.env.height - under()) },
  )
  const [busy, once] = useBusy()
  // It is where "Take control" was on the page before.
  const meant = useMeant()
  return (
    <Page
      title={wheel.mine() ? 'You are in control' : nameOf(props.of)}
      subtitle={
        wheel.mine() ? `${nameOf(props.of)}, ${wheel.brief()}` : wheel.lost() ? 'Only watching' : 'Taking control'
      }
      actions={
        <>
          <IconButton
            testTag="sideways"
            icon="maximize-2"
            label="Only the screen, sideways"
            onPress={() => push('sideways', { session: props.of.session })}
          />
          <More of={props.of} />
        </>
      }
      bottom={
        <Column gap={10} padding={[10, 16, 12, 16]}>
          <NotYours of={props.of} wheel={wheel} />
          <Show when={controls()}>
            <KeyRow of={props.of} enabled={wheel.mine()} />
            <ChordRow of={props.of} enabled={wheel.mine()} />
            <TypeField of={props.of} enabled={wheel.mine()} />
          </Show>
          <Row gap={8} align="center">
            <KeysButton />
            <PadButton />
            <Button
              testTag="give-back"
              kind="primary"
              weight={1}
              loading={busy()}
              onPress={() =>
                meant() &&
                void once(async () => {
                  await wheel.back()
                  iii.nav.pop(page)
                })
              }
            >
              {wheel.end()}
            </Button>
          </Row>
        </Column>
      }
    >
      <Column weight={1}>
        <Driven of={props.of} mine={wheel.mine()} view={view} weight={1} />
        <Row gap={8} padding={[4, 16]} align="center" visible={controls() || wheel.lost()}>
          <Text role="small" tone="muted" weight={1} testTag="how">
            {wheel.lost()
              ? 'Only watching, nothing is sent'
              : trackpad()
                ? 'A drag moves the pointer. A tap clicks.'
                : view.near()
                  ? 'A tap clicks. A drag moves the picture.'
                  : 'A tap clicks. A drag scrolls.'}
          </Text>
          <Button testTag="near" kind="ghost" small onPress={() => view.toggle()}>
            {view.near() ? 'Whole screen' : 'Larger'}
          </Button>
        </Row>
        <Divider />
      </Column>
    </Page>
  )
}
