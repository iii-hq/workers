/** One key (board S4): its fields, its JSON, and the changes waiting to be saved. */

import {
  Column,
  createSignal,
  IconButton,
  type NodeRef,
  Page,
  Row,
  Scroll,
  Segmented,
  usePage,
} from '@iii-dev/native-ui'
import { useEditor } from '../editor'
import { stale, useLive } from '../live'
import { useNeighbours } from '../scope'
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
} from '../value'

export function KeyPage() {
  useLive()
  const page = usePage()
  const scope = String(page.params.scope ?? '')
  const key = String(page.params.key ?? '')
  const editor = useEditor(scope, key)
  const neighbours = useNeighbours(scope)
  const [as, setAs] = createSignal(editor.textError() === null ? FIELDS : JSON_TEXT)
  let more: NodeRef | undefined
  return (
    <Page
      title={key || '(no name)'}
      subtitle={[scope || '(no name)', stale()].filter(Boolean).join(' · ')}
      actions={
        <>
          <IconButton testTag="copy" icon="copy" label="Copy the value" onPress={() => copyValue(editor)} />
          <IconButton
            ref={(node) => (more = node)}
            testTag="more"
            icon="ellipsis"
            label="More"
            onPress={() => void keyMenu(more ?? null, editor, () => page.pop())}
          />
        </>
      }
      bottom={<SaveBar editor={editor} />}
    >
      <Scroll weight={1}>
        <Column gap={16} padding={[0, 0, 16, 0]}>
          <Column gap={16} padding={[16, 16, 0, 16]}>
            <Row align="center" justify="end" gap={12}>
              <WrittenBy editor={editor} />
              <Segmented testTag="as" compact options={['Fields', 'JSON']} selected={as()} onSelect={setAs} />
            </Row>
            <Notices editor={editor} />
            <ValueBody editor={editor} neighbours={neighbours()} as={as()} editable />
          </Column>
          <LastWrites editor={editor} inset={16} />
          <WhoListens editor={editor} inset={16} />
        </Column>
      </Scroll>
    </Page>
  )
}
