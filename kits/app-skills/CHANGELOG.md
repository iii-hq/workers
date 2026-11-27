# Changelog

## 0.1.0

- **`iii-storage`**, the first app skill. A Claude Code agent on the engine's machine uploads a file to the engine's
  storage and gives the user the key, a signed download link (24 hours) and an `iii://storage/<bucket>/<key>` link that
  opens the file in the iii app's Storage. It finds the engine by itself (the one the user names, iii's default
  address, else `iii ps --json`, asking when several qualify or one does not answer), uses the engine's own buckets
  (asking when there are several, stopping when there are none), never overwrites a key (`-2`, `-3`…), checks the
  stored size (a short copy is reported by key, never deleted on its own), and refuses obvious secret files and key-
  or token-shaped text, also inside archives and in a folder before it is packed.
