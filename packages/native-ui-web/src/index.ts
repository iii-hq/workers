/**
 * @iii-dev/native-ui-web: a browser host for native-ui bundles and React
 * components for every catalogue type. `NativeUiPreview` runs a bundle (the
 * exact output of `buildNativeUi`) in a Web Worker and draws it;
 * `mountNativeUi` does the same into a DOM element without React in the
 * caller. Import `@iii-dev/native-ui-web/styles.css` once.
 */

export * from './host'
export {
  type MountedNativeUi,
  mountNativeUi,
  NativeUiPreview,
  type NativeUiPreviewProps,
  WIDE_AT,
} from './render/preview'
export { HostView, type HostViewProps, useHostState } from './render/view'
