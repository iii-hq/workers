#!/bin/sh
# The gh of this machine, with nothing of whoever runs the tests: no sign-in,
# no configuration, no token of theirs. What the worker takes for a token is
# the directory of a configuration that sends every request to a socket of the
# test, whatever its host; the proxy is a port where nobody listens, for a
# request that would go around it.
exec env -i PATH="$PATH" HOME="$GH_TOKEN" GH_CONFIG_DIR="$GH_TOKEN" \
  GH_ENTERPRISE_TOKEN=not-a-token HTTPS_PROXY=http://127.0.0.1:9 HTTP_PROXY=http://127.0.0.1:9 \
  GH_TELEMETRY=disabled GH_PROMPT_DISABLED=1 GH_NO_UPDATE_NOTIFIER=1 gh "$@"
