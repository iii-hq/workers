/**
 * IconButton is a button that is only an icon. Its `label` is required: what
 * a screen reader says. `active` marks a toggle that is on; `tone` colors it.
 */
import { Card, Column, createSignal, defineApp, IconButton, Page, Row, Scroll, Spacer, Text } from '@iii-dev/native-ui'

function Root() {
  const [starred, setStarred] = createSignal(false)
  const [muted, setMuted] = createSignal(false)
  const [pinned, setPinned] = createSignal(true)
  const [last, setLast] = createSignal('none')
  return (
    <Page
      title="IconButton"
      actions={<IconButton icon="search" label="Search" onPress={() => setLast('search, in the page actions')} />}
    >
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Text role="micro" tone="muted">
            active: a toggle
          </Text>
          <Card>
            <Row align="center" gap={4}>
              <Text role="strong" weight={1}>
                README.md
              </Text>
              <IconButton
                icon="star"
                label={starred() ? 'Unstar' : 'Star'}
                active={starred()}
                tone={starred() ? 'attention' : 'default'}
                onPress={() => setStarred(!starred())}
              />
              <IconButton
                icon={muted() ? 'volume-x' : 'volume-2'}
                label={muted() ? 'Unmute' : 'Mute'}
                active={muted()}
                onPress={() => setMuted(!muted())}
              />
              <IconButton
                icon={pinned() ? 'pin' : 'pin-off'}
                label={pinned() ? 'Unpin' : 'Pin'}
                active={pinned()}
                onPress={() => setPinned(!pinned())}
              />
            </Row>
          </Card>
          <Text role="micro" tone="muted">
            size: 16, 20 (default), 24
          </Text>
          <Row gap={4} align="center">
            <IconButton icon="settings" label="Settings, small" size={16} onPress={() => setLast('settings 16')} />
            <IconButton icon="settings" label="Settings" onPress={() => setLast('settings 20')} />
            <IconButton icon="settings" label="Settings, large" size={24} onPress={() => setLast('settings 24')} />
          </Row>
          <Text role="micro" tone="muted">
            tone, disabled
          </Text>
          <Row gap={4} align="center">
            <IconButton icon="trash-2" label="Delete" tone="danger" onPress={() => setLast('delete')} />
            <IconButton icon="check" label="Approve" tone="success" onPress={() => setLast('approve')} />
            <IconButton icon="share" label="Share" enabled={false} />
            <Spacer weight={1} />
            <IconButton
              icon="ellipsis-vertical"
              label="More"
              onPress={() => setLast('more')}
              onLongPress={() => setLast('more, held')}
            />
          </Row>
          <Text role="small" tone="muted">
            {`Last pressed: ${last()}`}
          </Text>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
