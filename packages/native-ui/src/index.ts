/// <reference path="./vm-globals.d.ts" />
/**
 * @iii-dev/native-ui: a worker's native app for the iii app (design:
 * ide/projects/worker-native-ui/design.md). TSX components that the host
 * draws as Jetpack Compose and SwiftUI, the `iii` capability object, the
 * hooks and the page table.
 */

// The Solid primitives and types an app needs, from the bundle's one copy of
// solid-js. Solid's own <Switch> (control flow) is not re-exported: `Switch`
// here is the toggle; import it from solid-js under another name when needed.
export {
  type Accessor,
  batch,
  type Component,
  catchError,
  children,
  createComputed,
  createContext,
  createEffect,
  createMemo,
  createRenderEffect,
  createResource,
  createRoot,
  createSelector,
  createSignal,
  ErrorBoundary,
  type FlowComponent,
  For,
  getOwner,
  Index,
  indexArray,
  type JSX,
  Match,
  mapArray,
  mergeProps,
  on,
  onCleanup,
  onMount,
  type ParentComponent,
  type ParentProps,
  type Resource,
  runWithOwner,
  type Setter,
  Show,
  type Signal,
  splitProps,
  untrack,
  useContext,
  type VoidComponent,
} from 'solid-js'
export { createStore, produce, reconcile, type SetStoreFunction, type Store, unwrap } from 'solid-js/store'
export { type AppDefinition, defineApp, type PageComponent, type PageOptions, type PageRef } from './app'
export * from './components'
export type {
  AvatarShape,
  Axis,
  BadgeVariant,
  BoxAlign,
  ButtonKind,
  ChartKind,
  ChipTone,
  CrossAlign,
  Curve,
  DotTone,
  ErrorCode,
  GaugeKind,
  Hue,
  ImageFit,
  ImeAction,
  KnownIcon,
  ListAnchor,
  MainArrange,
  Overflow,
  RemoteMode,
  StatChart,
  StatusVariant,
  StepState,
  TextAlign,
  TextRole,
  TimeStyle,
  ToastKind,
  Tone,
} from './generated/catalog'
export { CATALOG_VERSION, FEATURES, ICONS, LIMITS } from './generated/catalog'
export type { EventName } from './generated/events'
export type * from './generated/props'
export { useCall, useEnv, useNav, useObserve, usePage } from './hooks'
export {
  type CallOptions,
  type Env,
  type Iii,
  IiiError,
  iii,
  type KeyboardType,
  type KvStorage,
  type MenuAction,
  type Nav,
  type ObserveSource,
  type ShareFile,
  type ShareText,
  type ToastOptions,
  type Ui,
} from './iii'
export { lastPerKey } from './keys'
export { createList, itemHandler, List, type ListProps, type ListSource } from './list'
export type {
  Binding,
  Bound,
  ChartSeries,
  ChartThreshold,
  IconName,
  JsonObject,
  JsonValue,
  LineMarks,
  NodeRef,
  Padding,
  Prop,
  StepItem,
  Unsubscribe,
} from './types'
export { parseUrl } from './url'
export { SDK_VERSION } from './version'
export {
  defineWidget,
  type FromParam,
  type ManyParam,
  type NumberParam,
  type OneParam,
  type ParamDeclaration,
  type ParamOption,
  type ParamOptionInput,
  type ParamSpec,
  type ParamValue,
  type ParamValues,
  type ParamWhen,
  param,
  type TextParam,
  type ToggleParam,
  useWidget,
  WIDGET_SIZES,
  type WidgetDeclaration,
  type WidgetDefinition,
  type WidgetHandle,
  type WidgetOptions,
  type WidgetSize,
  type WidgetSurface,
} from './widget'
