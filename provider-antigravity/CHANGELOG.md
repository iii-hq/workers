# Changelog

## Unreleased

### Changed

- **agy gets the worker's proxy and certificate variables**, in turns too:
  `HTTP_PROXY`, `HTTPS_PROXY`, `ALL_PROXY`, `NO_PROXY` (and in lower case),
  `SSL_CERT_FILE`, `SSL_CERT_DIR`, `NODE_EXTRA_CA_CERTS`, `CURL_CA_BUNDLE` and
  `REQUESTS_CA_BUNDLE`. Before, behind a proxy, agy couldn't reach Google. A
  worker started with a proxy that agy must not use needs `NO_PROXY`, or to be
  started without it.

- **Signing in is `agy login`** in the setup screen, `status.login.command` and
  the error texts, not `agy acp --login`, which refuses once agy has a sign-in
  made by `agy login`. For an agy older than 1.5.28 they say
  `agy update && agy login`.

### Added

- **agy's account behind `harness::accounts::*`**: the worker holds the account
  family `antigravity` (`provider::antigravity::accounts::*`, internal and
  denied to agents). A client can sign agy in with a page and a code, sign it
  out, and show who is signed in and the usage. Needs agy 1.5.28.
