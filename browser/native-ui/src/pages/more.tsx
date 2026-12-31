/** The three dots of a page's bar (Phone-More): four things at hand, and three groups. */

import {
  Card,
  Column,
  Divider,
  Icon,
  IconButton,
  iii,
  ListRow,
  Row,
  Segmented,
  Sheet,
  Show,
  Text,
} from '@iii-dev/native-ui'
import { displayUrl, isBlank } from '../address'
import { type OpenTab, sessionOf } from '../state'
import { Tile } from './held'

/** What a person does with a page besides using it; a failure is said by whoever runs it. */
export interface Acts {
  forward: () => unknown
  reload: () => unknown
  find: () => unknown
  picture: () => unknown
  /** Begins a recording, or stops the one there is. */
  record: () => unknown
  recordings: () => unknown
  wrong: () => unknown
  visits: () => unknown
  zoom: (action: 'in' | 'out' | 'reset') => unknown
  phone: (on: boolean) => unknown
  type: () => unknown
  copy: () => unknown
  share: () => unknown
  outside: () => unknown
  forget: () => unknown
  close: () => unknown
}

export function MoreSheet(props: {
  tab: OpenTab
  title: string
  /** Whether it is recorded now, and how many recordings of it there are. */
  recording: boolean
  recordings: number
  /** It is about to begin or to end: neither can be asked for. */
  recordBusy: boolean
  open: boolean
  acts: Acts
  run: (act: () => unknown) => void
  onClose: () => void
}) {
  const tab = props.tab
  const readOnly = () => sessionOf(tab.id)?.read_only === true
  const online = () => iii.env.online
  const wrong = () => sessionOf(tab.id)?.wrong ?? 0
  const blank = () => isBlank(tab.url())
  /** Most of it goes on elsewhere, on the page or in a question. */
  const leave = (act: () => unknown) => () => {
    props.onClose()
    props.run(act)
  }
  const stay = (act: () => unknown) => () => props.run(act)
  const acts = props.acts
  return (
    <Sheet testTag="more" open={props.open} onDismiss={props.onClose}>
      <Column gap={14} padding={[4, 0, 16, 0]}>
        <Row gap={4}>
          <Column weight={1} gap={2}>
            <Text testTag="more-title" role="strong" maxLines={2} text={props.title} />
            <Show when={!blank()}>
              <Text role="codeSmall" tone="muted" maxLines={1} text={displayUrl(tab.url())} />
            </Show>
          </Column>
          <Show when={!blank()}>
            <IconButton testTag="more-copy" icon="copy" label="Copy the address" onPress={stay(acts.copy)} />
            <IconButton testTag="more-share" icon="share-2" label="Share the address" onPress={stay(acts.share)} />
          </Show>
        </Row>
        <Row gap={8}>
          <Tile testTag="more-reload" icon="refresh-cw" text="Reload" enabled={online()} onPress={leave(acts.reload)} />
          <Tile testTag="more-find" icon="search" text="Find" enabled={online()} onPress={leave(acts.find)} />
          <Tile testTag="more-picture" icon="camera" text="Picture" enabled={online()} onPress={leave(acts.picture)} />
          <Tile
            testTag="more-record"
            icon={props.recording ? 'circle-stop' : 'film'}
            text={props.recording ? 'Stop' : 'Record'}
            enabled={online() && !props.recordBusy}
            onPress={leave(acts.record)}
          />
        </Row>
        <Card gap={0} padding={[1, 0]}>
          <ListRow
            testTag="more-wrong"
            title="What went wrong"
            leading={<Icon name="circle-alert" size={18} tone={wrong() ? 'danger' : 'default'} />}
            trailing={
              <Show when={wrong()}>
                <Text testTag="more-wrong-count" role="small" tone="muted" text={String(wrong())} />
              </Show>
            }
            onPress={leave(acts.wrong)}
          />
          <Divider />
          <Show when={props.recordings > 0}>
            <ListRow
              testTag="more-recordings"
              icon="file-video"
              title="Recordings"
              trailing={
                <Text testTag="more-recordings-count" role="small" tone="muted" text={String(props.recordings)} />
              }
              onPress={leave(acts.recordings)}
            />
            <Divider />
          </Show>
          <ListRow testTag="more-visits" icon="history" title="Where this tab was" onPress={leave(acts.visits)} />
          <Divider />
          <ListRow
            testTag="more-forward"
            icon="arrow-right"
            title="Forward"
            enabled={online()}
            onPress={leave(acts.forward)}
          />
        </Card>
        <Card gap={0} padding={[1, 0]}>
          <Show when={!readOnly()}>
            <ListRow
              testTag="more-phone"
              icon="monitor"
              title="Show the site as"
              trailing={
                <Row>
                  <Segmented
                    testTag="more-phone-as"
                    compact
                    options={['Phone', 'Computer']}
                    selected={tab.phone() ? 0 : 1}
                    onSelect={(i: number) => props.run(() => acts.phone(i === 0))}
                  />
                </Row>
              }
            />
            <Divider />
          </Show>
          <ListRow
            testTag="more-zoom"
            icon="zoom-in"
            title="Zoom"
            trailing={
              <Row gap={0}>
                <IconButton testTag="zoom-out" icon="minus" label="Smaller" onPress={stay(() => acts.zoom('out'))} />
                <Text
                  testTag="zoom-reset"
                  width={52}
                  align="center"
                  role="small"
                  text={`${tab.zoom()}%`}
                  onPress={stay(() => acts.zoom('reset'))}
                />
                <IconButton testTag="zoom-in" icon="plus" label="Larger" onPress={stay(() => acts.zoom('in'))} />
              </Row>
            }
          />
        </Card>
        <Card gap={0} padding={[1, 0]}>
          <Show when={!readOnly()}>
            <ListRow testTag="more-type" icon="keyboard" title="Type into the page" onPress={leave(acts.type)} />
            <Divider />
          </Show>
          <ListRow testTag="more-outside" icon="external-link" title="Open in browser" onPress={leave(acts.outside)} />
          <Divider />
          <ListRow
            testTag="more-forget"
            icon="trash-2"
            title="Forget this site"
            trailing={<Text role="small" tone="muted" text="Cookies and sign-in" />}
            onPress={leave(acts.forget)}
          />
          <Divider />
          <ListRow testTag="more-close" icon="x" title="Close tab" onPress={leave(acts.close)} />
        </Card>
      </Column>
    </Sheet>
  )
}
