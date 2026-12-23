// Brings to its end every animation that has one: a picture taken halfway through a fade shows a page that is never
// like that. One that repeats for ever, is paused or follows the scroll stays where it is.
async () => {
  const frame = () => new Promise((done) => requestAnimationFrame(done))
  const running = () =>
    Document.prototype.getAnimations.call(document).filter(
      (it) =>
        it.playState === 'running' &&
        it.timeline instanceof DocumentTimeline &&
        Number.isFinite(it.effect?.getComputedTiming().endTime),
    )
  // The end of one may begin another.
  for (let round = 0; round < 10; round++) {
    const now = running()
    if (!now.length) return
    for (const it of now) {
      try {
        it.finish()
      } catch {
        // One that can't be finished is left as it is.
      }
    }
    await frame()
    await frame()
  }
}
