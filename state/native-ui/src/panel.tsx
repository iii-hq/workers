/** A key beside the list it was picked from (boards S6 and S7): to read first, and to edit when asked. */

import {
  Button,
  Card,
  Column,
  createSignal,
  IconButton,
  type JSX,
  type NodeRef,
  Row,
  Scroll,
  Segmented,
  Show,
  Text,
} from '@iii-dev/native-ui'
import { isPinned, togglePin } from './device'
import { useEditor } from './editor'
import type { ScopeData } from './scope'
import {
  copyValue,
  FIELDS,
  JSON_TEXT,
  keyMenu,
  LastWrites,
  Notices,
  SaveBar,
  ValueBody,
  WhoListens,
  WrittenBy,
} from './value'

/**
 * `width`: the panel's in dp when it is known. `back`: it is drawn over the
 * keys it was picked from, and closing it goes back to them.
 */
export function KeyPanel(props: {
  data: ScopeData
  name: string
  close: () => void
  compared?: string | null
  width?: number
  back?: boolean
}): JSX.Element {
  const editor = useEditor(props.data.scope, props.name)
  const unread = () => editor.textError() !== null
  const [as, setAs] = createSignal(unread() ? JSON_TEXT : FIELDS)
  const [asked, setAsked] = createSignal(false)
  const editing = () => asked() || editor.dirty() || unread()
  let more: NodeRef | undefined
  return (
    <Column testTag="panel" weight={1}>
      <Scroll weight={1}>
        <Column gap={16} padding={[0, 0, 20, 0]}>
          <Column gap={16} padding={[20, 20, 0, 20]}>
            <Row gap={12} align="start">
              <Show when={props.back}>
                <IconButton testTag="back-to-keys" icon="arrow-left" label="Back to the keys" onPress={props.close} />
              </Show>
              <Column weight={1} gap={2}>
                <Text role="small" tone="muted" maxLines={1}>
                  {props.data.scope}
                </Text>
                <Text testTag="panel-title" role="title" selectable maxLines={2} overflow="middle">
                  {props.name || '(no name)'}
                </Text>
              </Column>
              <Show when={!props.back}>
                <IconButton testTag="close" icon="x" label="Close" onPress={props.close} />
              </Show>
            </Row>
            <Row gap={8} wrap align="center">
              <Button
                testTag="edit"
                small
                kind={editing() ? 'outline' : 'primary'}
                enabled={editor.held().status === 'ready' && !editor.wide() && !editor.dirty() && !unread()}
                onPress={() => setAsked((on) => !on)}
              >
                {editing() ? 'Editing' : 'Edit'}
              </Button>
              <Button
                testTag="pin"
                small
                kind="outline"
                icon={isPinned(editor.scope, editor.key) ? 'pin-off' : 'pin'}
                onPress={() => void togglePin(editor.scope, editor.key)}
              >
                {isPinned(editor.scope, editor.key) ? 'Unpin' : 'Pin'}
              </Button>
              <Button testTag="copy" small kind="outline" icon="copy" onPress={() => copyValue(editor)}>
                Copy
              </Button>
              <IconButton
                ref={(node) => (more = node)}
                testTag="more"
                icon="ellipsis"
                label="More"
                onPress={() => void keyMenu(more ?? null, editor, props.close)}
              />
            </Row>
            <Row align="center" gap={12}>
              <Segmented testTag="as" compact options={['Fields', 'JSON']} selected={as()} onSelect={setAs} />
              <WrittenBy editor={editor} />
            </Row>
            <Notices editor={editor} />
            <ValueBody editor={editor} neighbours={props.data.neighbours()} as={as()} editable={editing()} />
            <Show when={props.compared}>
              <Card testTag="compared" gap={4}>
                <Text role="strong">Compared with the rest</Text>
                <Text role="small" tone="secondary">
                  {props.compared}
                </Text>
              </Card>
            </Show>
          </Column>
          <LastWrites editor={editor} inset={20} />
          <WhoListens editor={editor} inset={20} />
        </Column>
      </Scroll>
      <SaveBar editor={editor} width={props.width} />
    </Column>
  )
}
