/** What is known of a file, beside the folder it is in. */
import {
  Button,
  Column,
  createMemo,
  FileFace,
  FileView,
  IconButton,
  type NodeRef,
  Page,
  Row,
  Scroll,
  Show,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { copyLink, download } from '../actions'
import { type Stored, whole } from '../api'
import { hasPages, kindWords, nameOf } from '../kinds'
import { faceOf } from '../piece'
import { asItIs } from '../version'
import { grouped, sizeOf } from '../words'

/** How tall a file is beside its folder: a page of a PDF, as wide as the column, nearly whole. */
const VIEWER = 440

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
      {line('Size', () => (f().size < 1024 ? sizeOf(f().size) : `${sizeOf(f().size)} (${grouped(f().size)} bytes)`))}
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

const Face = (props: { file: Stored; onPress(): void }) => {
  const face = createMemo(() => faceOf(props.file))
  return (
    <FileFace
      testTag="beside-face"
      name={face().name}
      mime={face().mime ?? undefined}
      size={face().size}
      file={face().file ?? undefined}
      pictures={face().pictures ?? undefined}
      height={260}
      width={-1}
      onPress={props.onPress}
    />
  )
}

/** The file as it is now, what is known of it, and what to do with it. */
const About = (props: { file: Stored; onWrong(why: string): void; onOpen(f: Stored): void }) => {
  const f = () => props.file
  const open = () => props.onOpen(f())
  return (
    <>
      <Show when={hasPages(f())} fallback={<Face file={f()} onPress={open} />}>
        <FileView
          testTag="beside-file"
          rest
          height={VIEWER}
          width={-1}
          file={whole(f())}
          name={nameOf(f().key)}
          mime={f().content_type ?? undefined}
          size={f().size}
          none={<Face file={f()} onPress={open} />}
          onError={(why: string) => props.onWrong(why)}
        />
      </Show>
      <Details of={f()} />
      <Row gap={8} padding={16}>
        <Button kind="primary" testTag="open" onPress={open}>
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

const More = (props: { file: Stored; onMenu(anchor: NodeRef | null, f: Stored): void }) => {
  let more: NodeRef | undefined
  return (
    <IconButton
      ref={more}
      icon="ellipsis"
      label="More"
      testTag="file-more"
      onPress={() => props.onMenu(more ?? null, props.file)}
    />
  )
}

/** What both do with a file: `onMenu` and `onOpen` get it as it is now, as its viewer does. */
interface Shown {
  file: Stored
  onOpen(f: Stored): void
  onMenu(anchor: NodeRef | null, f: Stored): void
}

/** The page beside a list. */
export const Beside = (props: Shown) => {
  const [f, wrong] = asItIs(() => props.file)
  return (
    <Page title={nameOf(f().key)} testTag="beside" actions={<More file={f()} onMenu={props.onMenu} />}>
      <Column weight={1}>
        <About file={f()} onWrong={wrong} onOpen={props.onOpen} />
      </Column>
    </Page>
  )
}

const LAST = 380

/** The last of the columns. Its title has a width of its own: the desktop gives no share to anything inside a sideways Scroll. */
export const Last = (props: Shown) => {
  const [f, wrong] = asItIs(() => props.file)
  return (
    <Column width={LAST} height={-1} testTag="beside">
      <Row gap={8} align="center" padding={[10, 8, 10, 16]}>
        <Column width={LAST - 72}>
          <Text role="strong" maxLines={2} overflow="middle">
            {nameOf(f().key)}
          </Text>
        </Column>
        <More file={f()} onMenu={props.onMenu} />
      </Row>
      <Scroll weight={1}>
        <About file={f()} onWrong={wrong} onOpen={props.onOpen} />
      </Scroll>
    </Column>
  )
}
