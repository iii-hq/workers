/**
 * The Workers page's cards and the package table in one of them: the shared
 * card and table in the page's look (`pages/Workers/workers.css`).
 */

import type { ComponentProps } from 'react'
import {
  Card,
  CardContent,
  CardDescription,
  CardTitle,
} from '@/components/shadcn/card'
import { Table, TableCell, TableRow } from '@/components/shadcn/table'
import { cn } from '@/lib/utils'

export function WorkersCard(
  props: Omit<ComponentProps<typeof Card>, 'className' | 'size'>,
) {
  return <Card {...props} size="sm" className="wk-card" />
}

export function WorkersCardTitle(
  props: Omit<ComponentProps<typeof CardTitle>, 'className'>,
) {
  return <CardTitle {...props} className="wk-card-title" />
}

/** The line under a card's title; `machine` for a file or a pid. */
export function WorkersCardNote({
  machine = false,
  ...props
}: Omit<ComponentProps<typeof CardDescription>, 'className'> & {
  machine?: boolean
}) {
  return (
    <CardDescription
      {...props}
      className={cn('wk-card-note', machine && 'wk-machine')}
    />
  )
}

/** A card's parts, one under the other. */
export function WorkersCardStack(
  props: Omit<ComponentProps<typeof CardContent>, 'className'>,
) {
  return <CardContent {...props} className="flex flex-col gap-3" />
}

/** The start order: one step under the other. */
export function WorkersWaves(
  props: Omit<ComponentProps<typeof CardContent>, 'className'>,
) {
  return <CardContent {...props} className="wk-waves" />
}

/** A table runs from edge to edge of its card, and answers its width. */
export function WorkersTableArea(
  props: Omit<ComponentProps<typeof CardContent>, 'className'>,
) {
  return <CardContent {...props} className="@container px-0!" />
}

export function WorkersTable(
  props: Omit<ComponentProps<typeof Table>, 'className'>,
) {
  return <Table {...props} className="wk-table" />
}

/** The row of column names: nothing to click, so no hover. */
export function WorkersTableHeadRow(
  props: Omit<ComponentProps<typeof TableRow>, 'className'>,
) {
  return <TableRow {...props} className="hover:bg-transparent" />
}

/** The version a package declares, in the machine face. */
export function WorkersTableVersionCell(
  props: Omit<ComponentProps<typeof TableCell>, 'className'>,
) {
  return <TableCell {...props} className="wk-machine text-muted-foreground" />
}
