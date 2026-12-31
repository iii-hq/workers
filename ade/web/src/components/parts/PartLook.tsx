import { type ComponentType, createContext, type ReactNode, use } from 'react'
import { ErrorBoundary } from '@/components/ui/ErrorBoundary'
import { usePart } from '@/hooks/use-part-choices'
import type { PartKind, PartOffer } from '@/lib/parts/part-kind'

/** A look whose code is part of the page: there in the frame it is asked for. */
export interface ReadyPart<P> extends PartOffer {
  Component: ComponentType<P>
}

const Forced = createContext<Readonly<Record<string, string>>>({})

/** Draws one look whatever was chosen: for tests and stories. */
export function ForcePart({
  kind,
  look,
  children,
}: {
  kind: { readonly entry: string }
  look: string
  children: ReactNode
}) {
  return (
    <Forced value={{ ...use(Forced), [kind.entry]: look }}>{children}</Forced>
  )
}

/**
 * A place where a part is drawn, any number of them at once. A look that
 * throws gives way to the one that stands in.
 */
export function PartLook<P extends object>({
  kind,
  props,
}: {
  kind: PartKind<ReadyPart<P>>
  props: P
}) {
  const { offers, wanted } = usePart(kind)
  const forced = use(Forced)[kind.entry]
  const find = (key: string) => offers.find((offer) => offer.key === key)
  const standIn = find(kind.standIn)
  const part = find(forced ?? wanted) ?? standIn
  if (!part || !standIn) return null
  const { Component } = part
  const Instead = standIn.Component
  return (
    <ErrorBoundary
      key={`${part.key} ${part.revision}`}
      fallback={part === standIn ? undefined : () => <Instead {...props} />}
    >
      <Component {...props} />
    </ErrorBoundary>
  )
}
