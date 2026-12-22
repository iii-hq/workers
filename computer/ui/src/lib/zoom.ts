/**
 * The picture's zoom on the page: a pinch scales the live desktop image up
 * (never the desktop itself) so a phone can reach small targets. The view is
 * a scale and an offset applied to the image as a CSS transform (origin at
 * its top-left corner); the viewport maps a touch through the transformed
 * image, so clicks land where they look.
 *
 * Coordinates are the viewport surface's pixels. `image` is where the fitted
 * image sits in it before any zoom.
 */

export interface ZoomView {
  scale: number
  x: number
  y: number
}

export interface Box {
  left: number
  top: number
  width: number
  height: number
}

export interface Size {
  width: number
  height: number
}

export interface Point {
  x: number
  y: number
}

export const FIT: ZoomView = { scale: 1, x: 0, y: 0 }

/**
 * Where a zoomed picture smaller than the surface on the vertical axis sits:
 * centred (Touch, where the picture is centred at fit) or kept at its
 * laid-out top (Trackpad, where the pad's hints are below it).
 */
export type AlignY = 'center' | 'start'
export const MAX_ZOOM = 4

/**
 * One pinch step: scale by `factor` (between fit and MAX_ZOOM) keeping what
 * was under `from` under the fingers, which moved to `to`; then keep the
 * picture filling the surface wherever it is larger than it.
 */
export function zoomView(
  view: ZoomView,
  factor: number,
  from: Point,
  to: Point,
  image: Box,
  surface: Size,
  alignY: AlignY = 'center',
): ZoomView {
  if (!Number.isFinite(factor) || factor <= 0) return view
  const scale = Math.min(MAX_ZOOM, Math.max(1, view.scale * factor))
  // The image point under `from`, in unzoomed image pixels.
  const u = (from.x - image.left - view.x) / view.scale
  const v = (from.y - image.top - view.y) / view.scale
  return clampView(
    {
      scale,
      x: to.x - image.left - u * scale,
      y: to.y - image.top - v * scale,
    },
    image,
    surface,
    alignY,
  )
}

/**
 * Keep the zoomed picture where it can be seen: an axis where it is smaller
 * than the surface stays centred (or, vertically with `alignY` 'start', at
 * its laid-out top while it fits), and one where it is larger leaves no
 * empty band at either edge. Back at fit, the view is exactly FIT.
 */
export function clampView(
  view: ZoomView,
  image: Box,
  surface: Size,
  alignY: AlignY = 'center',
): ZoomView {
  if (view.scale <= 1) return FIT
  return {
    scale: view.scale,
    x: clampAxis(
      view.x,
      image.left,
      image.width * view.scale,
      surface.width,
      'center',
    ),
    y: clampAxis(
      view.y,
      image.top,
      image.height * view.scale,
      surface.height,
      alignY,
    ),
  }
}

function clampAxis(
  offset: number,
  start: number,
  length: number,
  room: number,
  align: AlignY,
): number {
  const edge = start + offset
  const placed =
    length <= room
      ? align === 'start'
        ? Math.min(start, room - length)
        : (room - length) / 2
      : Math.min(0, Math.max(room - length, edge))
  return placed - start
}

/**
 * The nearest spot of the picture (each axis 0 to 1) that shows on the
 * surface under `view`, `margin` px inside an edge that cuts the picture.
 */
export function nearestVisible(
  at: Point,
  view: ZoomView,
  image: Box,
  surface: Size,
  margin: number,
): Point {
  const axis = (pos: number, start: number, length: number, room: number) => {
    const low = start < 0 ? margin : start
    const high = start + length > room ? room - margin : start + length
    const shown = Math.min(high, Math.max(low, start + pos * length))
    return (shown - start) / length
  }
  return {
    x: axis(at.x, image.left + view.x, image.width * view.scale, surface.width),
    y: axis(
      at.y,
      image.top + view.y,
      image.height * view.scale,
      surface.height,
    ),
  }
}
