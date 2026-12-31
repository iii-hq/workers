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
import { copyLink, download, openFile } from '../actions'
import { type Stored, whole } from '../api'
import { sizeOf } from '../files'
import { kindWords, nameOf, shownAs } from '../kinds'
import { faceOf } from '../piece'
import { asItIs } from '../version'
import { grouped } from '../words'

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

/** The file, what is known of it, and what to do with it. */
const About = (props: { file: Stored; files(): readonly Stored[] }) => {
  const [f, wrong] = asItIs(() => props.file)
  const open = () => openFile(f(), props.files)
  return (
    <>
      <Show when={shownAs(f()) === 'viewer'} fallback={<Face file={f()} onPress={open} />}>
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
          onError={wrong}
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
export const Beside = (props: { file: Stored; files(): readonly Stored[]; onMenu(anchor: NodeRef | null): void }) => (
  <Page title={nameOf(props.file.key)} testTag="beside" actions={<More onMenu={props.onMenu} />}>
    <Column weight={1}>
      <About file={props.file} files={props.files} />
    </Column>
  </Page>
)

const LAST = 380

/** The last of the columns. Its title has a width of its own: the desktop gives no share to anything inside a sideways Scroll. */
export const Last = (props: { file: Stored; files(): readonly Stored[]; onMenu(anchor: NodeRef | null): void }) => (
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
      <About file={props.file} files={props.files} />
    </Scroll>
  </Column>
)
