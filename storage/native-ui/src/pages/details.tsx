/** What is known of a file, beside the folder it is in. */
import {
  Button,
  Column,
  IconButton,
  Image,
  type NodeRef,
  Page,
  Row,
  Scroll,
  Show,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { copyLink, download, openFile } from '../actions'
import { picture, type Stored } from '../api'
import { sizeOf } from '../files'
import { drawable, kindWords, nameOf } from '../kinds'
import { grouped } from '../words'

/** What is known of a file, a line each. */
export function Details(props: { of: Stored }) {
  const f = () => props.of
  const line = (label: string, value: () => string, mono = false) => (
    <Row gap={12} align="start">
      <Text role="small" tone="muted" width={96}>
        {label}
      </Text>
      <Text role={mono ? 'codeSmall' : 'small'} weight={1} selectable>
        {value()}
      </Text>
    </Row>
  )
  return (
    <Column gap={10} padding={16} testTag="details">
      {line('Kind', () => kindWords(f().key, f().content_type))}
      {line('Size', () => (f().size < 1000 ? sizeOf(f().size) : `${sizeOf(f().size)} (${grouped(f().size)} bytes)`))}
      <Row gap={12}>
        <Text role="small" tone="muted" width={96}>
          Modified
        </Text>
        <Timestamp role="small" at={Date.parse(f().last_modified)} style="dateTime" />
      </Row>
      {line('Content type', () => f().content_type ?? 'Not set', true)}
      {line('ETag', () => f().etag.replace(/"/g, ''), true)}
      {line('Path', () => `${f().bucket}/${f().key}`, true)}
    </Column>
  )
}

/** Its picture where it has one, what is known of it, and what to do with it. */
const About = (props: { file: Stored }) => {
  const f = () => props.file
  return (
    <>
      {/* Another file is another picture: the old one never stands for it. */}
      <Show when={drawable(f().key) && f().etag} keyed>
        {(_: string) => (
          <Image
            testTag="beside-picture"
            file={picture(f(), 640)}
            height={260}
            width={-1}
            onPress={() => openFile(f())}
          />
        )}
      </Show>
      <Details of={f()} />
      <Row gap={8} padding={16}>
        <Button kind="primary" testTag="open" onPress={() => openFile(f())}>
          Open
        </Button>
        <Button icon="link" testTag="copy" onPress={() => void copyLink(f().bucket, f().key)}>
          Copy link
        </Button>
        <Button icon="download" testTag="download" onPress={() => void download(f())}>
          Download
        </Button>
      </Row>
    </>
  )
}

const More = (props: { onMenu(anchor: NodeRef | null): void }) => {
  let more: NodeRef | undefined
  return (
    <IconButton
      ref={more}
      icon="ellipsis"
      label="More"
      testTag="file-more"
      onPress={() => props.onMenu(more ?? null)}
    />
  )
}

/** The page beside a list. */
export const Beside = (props: { file: Stored; onMenu(anchor: NodeRef | null): void }) => (
  <Page title={nameOf(props.file.key)} testTag="beside" actions={<More onMenu={props.onMenu} />}>
    <Column weight={1}>
      <About file={props.file} />
    </Column>
  </Page>
)

const LAST = 380

/** The last of the columns. Its title has a width of its own: the desktop gives no share to anything inside a sideways Scroll. */
export const Last = (props: { file: Stored; onMenu(anchor: NodeRef | null): void }) => (
  <Column width={LAST} height={-1} testTag="beside">
    <Row gap={8} align="center" padding={[10, 8, 10, 16]}>
      <Column width={LAST - 72}>
        <Text role="strong" maxLines={2} overflow="middle">
          {nameOf(props.file.key)}
        </Text>
      </Column>
      <More onMenu={props.onMenu} />
    </Row>
    <Scroll weight={1}>
      <About file={props.file} />
    </Scroll>
  </Column>
)
