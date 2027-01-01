import { Tabs, TabsList, TabsTrigger } from '@iii-dev/console-ui'
import { X } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { Tile } from '../bits'
import { Head, HeadButton } from '../head'
import { useScreen } from '../screen'

/** The parts of a view, under its name. */
export function PanelTabs<T extends string>({
  tabs,
  value,
  onChange,
}: {
  /** With a count only where there is one: "Pins 2". */
  tabs: readonly { id: T; label: string; count?: number }[]
  value: T
  onChange: (id: T) => void
}) {
  return (
    <Tabs className="tc-tabs" onValueChange={(id: string) => onChange(id as T)} value={value}>
      <TabsList>
        {tabs.map(({ id, label, count }) => (
          <TabsTrigger icon={false} key={id} value={id}>
            {count ? `${label} ${count}` : label}
          </TabsTrigger>
        ))}
      </TabsList>
    </Tabs>
  )
}

export function Panel({
  icon,
  title,
  about,
  actions,
  tabs,
  flush,
  onClose,
  children,
}: {
  /** Before the title, of what stands in the place of a conversation. */
  icon?: ReactNode
  title: string
  /** Under the title: what it is about. */
  about?: ReactNode
  /** Before what closes it. */
  actions?: ReactNode
  /** A [`PanelTabs`]. */
  tabs?: ReactNode
  /** The rows go from side to side. */
  flush?: boolean
  onClose: () => void
  children: ReactNode
}) {
  const { narrow } = useScreen()
  return (
    <section aria-label={title} className="tc-side">
      <Head
        back={narrow ? { label: 'Back', onClick: onClose } : undefined}
        glyph={icon ? <Tile own>{icon}</Tile> : undefined}
        sub={about}
        title={title}
      >
        {actions}
        {narrow ? null : (
          <HeadButton label="Close" onClick={onClose}>
            <X size={18} />
          </HeadButton>
        )}
      </Head>
      {tabs}
      {flush ? children : <div className="tc-panel">{children}</div>}
    </section>
  )
}
