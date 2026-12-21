/** The pinned keys: their order, the ones that ask first, and taking one off. */

import { type Bound, createEffect, createList, EmptyState, iii, List, ListRow, Page, Text } from '@iii-dev/native-ui'
import { arrangePins, loadDevice, pins } from '../device'
import type { Pin } from '../pins'

interface Item {
  id: string
  title: string
  subtitle: string
  pin: Pin
}

export function PinsPage() {
  void loadDevice()
  const rows = createList<Item>({ key: 'id' })
  createEffect(() =>
    rows.set(
      pins().map((pin) => ({
        id: JSON.stringify([pin.scope, pin.key]),
        title: pin.key || '(no name)',
        subtitle: [pin.scope, `number ${pin.n}`, pin.ask && 'always asks before it turns on']
          .filter(Boolean)
          .join(' · '),
        pin,
      })),
    ),
  )
  const menu = async (item: Item) => {
    const ask = !item.pin.ask
    const at = await iii.ui.actionMenu(null, {
      title: item.title,
      subtitle: item.pin.scope,
      actions: [
        {
          label: ask ? 'Always ask before it turns on' : 'Ask only when functions react',
          icon: ask ? 'shield' : 'shield-off',
        },
        { label: 'Unpin', icon: 'pin-off', destructive: true },
      ],
    })
    const same = (pin: Pin) => pin.scope === item.pin.scope && pin.key === item.pin.key
    if (at === 0) {
      const { ask: _, ...pin } = item.pin
      arrangePins(pins().map((one) => (same(one) ? { ...pin, ...(ask ? { ask } : {}) } : one)))
    } else if (at === 1) arrangePins(pins().filter((pin) => !same(pin)))
  }
  return (
    <Page title="Pinned keys" subtitle="Hold one to move it">
      <List
        testTag="pins"
        weight={1}
        dividers
        dragGroup="pins"
        source={rows}
        onDrop={(key, index) => {
          const moved = rows.get(key)
          if (!moved) return
          const rest = pins().filter((pin) => pin !== moved.pin)
          arrangePins([...rest.slice(0, index), moved.pin, ...rest.slice(index)])
        }}
        templates={[
          (row: Bound<Item>) => (
            <ListRow icon="grip-vertical" title={row.title} subtitle={row.subtitle} onPress={menu} />
          ),
        ]}
        empty={<EmptyState icon="pin" title="Nothing is pinned" description="Open a key and pin it from its menu." />}
        footer={
          <Text role="small" tone="muted" align="center" padding={16}>
            Only the names are kept on this device, never the values. A widget on Home finds a key by its number, which
            it keeps until you unpin it.
          </Text>
        }
      />
    </Page>
  )
}
