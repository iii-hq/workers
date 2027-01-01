/**
 * What says that a page is being recorded, and by whom: a line in the place
 * of its bar (Phone-Record), a pill over its foot on a computer, and a red
 * dot wherever the tab is only named.
 */

import { Button, Column, iii, Row, Show, Spinner, StatusDot, Text, Timestamp } from '@iii-dev/native-ui'
import type { Recording } from '../api'
import { clock } from '../format'
import { byWhom, type Film, filmOf, goesIn } from '../recordings'
import { since } from '../state'

/** How long it has been: the iii app counts; one that can't says since when. */
export function Clock(props: { from: number }) {
  if (!since(3)) return <Text testTag="film-clock" role="small" text={`Since ${clock(props.from)}`} />
  return <Timestamp testTag="film-clock" at={props.from} style="elapsed" role="code" />
}

/** With the padding it is as high as the bar whose place it takes, so that the page keeps its size: a video has one. */
const HIGH = 44

export function Recorder(props: { film: Film; onStop: () => void; onPress?: () => void }) {
  const rec = () => props.film.rec
  const busy = () => props.film.busy
  return (
    <Row testTag="recorder" gap={12} padding={[6, 8, 6, 16]}>
      <Show when={!busy()} fallback={<Spinner testTag="recorder-busy" size={16} />}>
        <StatusDot tone="alert" pulse />
        <Show when={props.film.since}>{(from: () => number) => <Clock from={from()} />}</Show>
      </Show>
      <Column testTag="recorder-says" weight={1} height={HIGH} justify="center">
        <Text
          testTag="recorder-who"
          width={-1}
          role="small"
          maxLines={1}
          text={
            busy() === 'starting'
              ? 'Starting to record'
              : busy() === 'stopping'
                ? 'Saving the video'
                : byWhom(rec() as Recording)
          }
          onPress={props.onPress}
        />
        <Show when={rec()}>
          <Text
            testTag="recorder-film"
            width={-1}
            role="small"
            tone="muted"
            maxLines={1}
            text={goesIn(rec() as Recording)}
            onPress={props.onPress}
          />
        </Show>
      </Column>
      <Show when={!busy()}>
        <Button testTag="recorder-stop" kind="primary" small enabled={iii.env.online} onPress={props.onStop}>
          Stop
        </Button>
      </Show>
    </Row>
  )
}

/** A tab that is recorded, where it is one of many. */
export function Recorded(props: { id: string }) {
  return (
    <Show when={filmOf(props.id)}>
      <Row testTag={`recorded:${props.id}`} gap={6}>
        <StatusDot tone="alert" />
        <Text role="small" tone="danger" maxLines={1} text="Recording" />
      </Row>
    </Show>
  )
}
