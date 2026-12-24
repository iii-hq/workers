/** What the bundle that ships is built with: build.mjs writes it, and test/shipped.test.ts opens the same one. */
export const SHIPS = {
  ns: 'iii-cloud',
  // 640 KiB: every project, its deploys, its logs and the inside of each environment are one app, twice the usual
  // limit. The iii app takes 1 MiB; at 303 KiB a new version compiles once and then evaluates in 3 to 4 ms.
  failBytes: 655_360,
  // The other tests look for these: they build a bundle of their own, with every tag (test/global-setup.ts).
  dropTestTags: true,
  shortChildren: true,
  dropUnusedTypes: true,
}
