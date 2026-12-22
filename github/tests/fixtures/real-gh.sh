#!/bin/sh
# The gh of this machine, with nothing of whoever runs the tests: no sign-in,
# no configuration, no token of theirs. Its own host is a port where nobody
# listens, so nothing it is asked leaves the machine.
exec env -i PATH="$PATH" HOME=/nonexistent GH_CONFIG_DIR=/nonexistent \
  GH_HOST=127.0.0.1:9 GH_ENTERPRISE_TOKEN=not-a-token GH_PROMPT_DISABLED=1 GH_NO_UPDATE_NOTIFIER=1 gh "$@"
