/** 44px under a finger, around the middle of the `relative` button it is in. */
export function TouchTarget() {
  return (
    <span
      aria-hidden
      className="absolute top-1/2 left-1/2 size-full min-h-11 min-w-11 -translate-1/2 pointer-fine:hidden"
    />
  )
}
