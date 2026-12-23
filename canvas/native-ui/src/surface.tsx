/** The surface of an open canvas, with what can be done with the screen that is picked. */

import { Button, Show, Canvas as Surface } from '@iii-dev/native-ui'
import type { Desk } from './desk'
import { screens } from './model/words'
import { isWide } from './ui'

export function DeskSurface(props: { desk: Desk; testTag?: string; inset?: { bottom: number } }) {
  const { desk } = props
  const title = () => desk.drawing()?.head.title ?? ''
  return (
    <Surface
      testTag={props.testTag ?? 'surface'}
      width={-1}
      height={-1}
      weight={1}
      label={`${title()}, ${screens(desk.boards().length)}`}
      boards={desk.surface()}
      labels={desk.labels()}
      pins={desk.pins()}
      cursor={desk.cursor()}
      selected={desk.selected()}
      mode={desk.aiming() ? 'point' : 'browse'}
      view={desk.view()}
      playing={desk.live()}
      onPress={desk.press}
      onLongPress={(of) => void desk.menu(of as string | null)}
      onSelect={(id) => {
        const section = id.startsWith('section ') ? id.slice(8) : null
        if (section === null) return desk.select(id)
        const of = desk.boards().filter((b) => b.section === section)
        desk.goTo(of.map((b) => b.id))
      }}
      onOpen={desk.openPin}
      map={desk.map()}
      inset={props.inset}
      onRegion={(x, y, w, h, zoom) => desk.rested({ x, y, w, h, zoom })}
      onLink={desk.link}
      onPlay={desk.play}
      onDismiss={desk.onEscape}
      // While one writes it would lie over the spot, and a press on a screen only moves the note.
      bar={
        <Show when={isWide() && desk.picked() && desk.past() === null && (!desk.writing() || desk.playing())}>
          <Show
            when={desk.playing()}
            fallback={
              <>
                <Button
                  testTag="bar-play"
                  small
                  kind="ghost"
                  icon="circle-play"
                  keys="p"
                  visible={!!desk.picked()?.page}
                  onPress={() => desk.play(desk.selected() as string)}
                >
                  Play
                </Button>
                <Button
                  testTag="bar-note"
                  small
                  kind="ghost"
                  icon="message-square-plus"
                  keys="n"
                  onPress={desk.startNote}
                >
                  Note
                </Button>
                <Button
                  testTag="bar-png"
                  small
                  kind="ghost"
                  icon="image"
                  keys="c"
                  loading={desk.copying() === 'png'}
                  onPress={() => void desk.copyAs('png')}
                >
                  PNG
                </Button>
                <Button
                  testTag="bar-html"
                  small
                  kind="ghost"
                  icon="code"
                  keys="shift+c"
                  visible={!!desk.picked()?.live}
                  loading={desk.copying() === 'html'}
                  onPress={() => void desk.copyAs('html')}
                >
                  HTML
                </Button>
              </>
            }
          >
            <Button testTag="bar-stop" small kind="ghost" icon="square" onPress={desk.stopPlaying}>
              Stop
            </Button>
          </Show>
        </Show>
      }
    />
  )
}
