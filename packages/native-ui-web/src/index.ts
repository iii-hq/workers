/**
 * @iii-dev/native-ui-web: a browser host for native-ui bundles and React
 * components for every catalogue type. `NativeUiPreview` runs a bundle (the
 * exact output of `buildNativeUi`) in a Web Worker and draws it;
 * `mountNativeUi` does the same into a DOM element without React in the
 * caller; `NativeUiStill` draws a tree in named form with no VM (a
 * thumbnail). Import `@iii-dev/native-ui-web/styles.css` once.
 */

export * from './host'
export {
  type MountedNativeUi,
  mountNativeUi,
  NativeUiPreview,
  type NativeUiPreviewProps,
  WIDE_AT,
} from './render/preview'
export { NativeUiStill, type NativeUiStillProps } from './render/still'
export { HostView, type HostViewProps, useHostState } from './render/view'
