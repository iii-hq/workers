/** The pieces the pages share. */

import {
  type Accessor,
  Button,
  Card,
  type Component,
  EmptyState,
  Image,
  iii,
  type JsonObject,
  Show,
  Spinner,
  StatusPanel,
  Text,
} from '@iii-dev/native-ui'
import { ask } from './actions'
import type { NoPictures } from './model/api'
import type { Picture } from './model/library'
import { OnScreen, useCanvases, usePlace } from './store'

/** A page of the app: it follows the worker, and what is in it knows when another page covers it. */
export const screen = (View: Component<{ params: JsonObject }>) => (props: { params: JsonObject }) => {
  useCanvases()
  return (
    <OnScreen.Provider value={usePlace()}>
      <View params={props.params} />
    </OnScreen.Provider>
  )
}

export const isWide = (): boolean => iii.env.windowClass === 'wide'
/** Room for the whole table, or for a surface with its notes beside it at their full width. */
export const isRoomy = (): boolean => isWide() && (iii.env.width || 1200) >= 1000

/** Before there is anything to show: reading, or why not. */
export function Waiting(props: { what: string; error: string; retry: () => void }) {
  return (
    <Show when={props.error} fallback={<Spinner testTag="loading" padding={32} alignSelf="center" />}>
      <EmptyState
        testTag="error"
        icon={iii.env.online ? 'circle-alert' : 'wifi-off'}
        title={`Couldn’t read ${props.what}`}
        description={props.error}
        actions={
          <Button testTag="retry" small enabled={iii.env.online} onPress={() => props.retry()}>
            Try again
          </Button>
        }
      />
    </Show>
  )
}

/** A screen's picture, cut at its bottom; before it has one, its name on a plain card of its size. */
export function Shot(props: {
  picture: Picture
  radius: number
  label?: string
  testTag?: string
  onPress?: () => void
}) {
  return (
    <Show
      when={props.picture.file}
      fallback={
        <Card
          width={props.picture.w}
          height={props.picture.h}
          padding={8}
          a11yLabel={props.label ?? props.picture.title}
          testTag={props.testTag}
          onPress={props.onPress}
        >
          <Text role="small" tone="muted" maxLines={4}>
            {props.picture.title}
          </Text>
        </Card>
      }
    >
      {(file: Accessor<NonNullable<Picture['file']>>) => (
        <Image
          testTag={props.testTag}
          a11yLabel={props.label ?? props.picture.title}
          file={file()}
          width={props.picture.w}
          height={props.picture.h}
          fit="cover"
          anchor="top"
          radius={props.radius}
          onPress={props.onPress}
        />
      )}
    </Show>
  )
}

/** The library, or a project of it, before the first canvas. */
export function NoCanvas() {
  return (
    <EmptyState
      testTag="empty"
      icon="layout-grid"
      title="No canvas yet"
      description="Ask an agent to draw the screens of what you have in mind. They come here, side by side, and you write on them what should change."
      actions={
        <Button testTag="ask" kind="primary" icon="message-circle" onPress={() => void ask()}>
          Ask an agent
        </Button>
      }
    />
  )
}

/** Said over screens that have no pictures: the canvas works, only they are missing. */
export function NoPicturesNotice(props: { why: NoPictures | null }) {
  const missing = () => props.why?.code === 'chromium_missing'
  return (
    <Show when={props.why}>
      {(said: Accessor<NoPictures>) => (
        <StatusPanel
          testTag="no-pictures"
          variant="warn"
          icon="image"
          padding={[10, 16]}
          headline={missing() ? 'The screens have no pictures yet' : 'Some pictures can’t be made now'}
          detail={
            missing()
              ? 'The engine has no Chromium to draw them with. An agent can install it.'
              : said().why || 'The browser that draws them doesn’t answer.'
          }
          action={
            <Button
              testTag="install"
              small
              visible={missing()}
              onPress={() =>
                void iii.chat.start(
                  'Install Chromium on this engine with browser::chromium::install: the canvas worker needs it to draw the screens. ',
                )
              }
            >
              Ask for it
            </Button>
          }
        />
      )}
    </Show>
  )
}
