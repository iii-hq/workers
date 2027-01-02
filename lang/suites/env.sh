# The environment of every suite: a plain user, CI's toolchain, one compile cache. setup.sh puts it in the work folder.
export HOME=/work CARGO_HOME=/work/.cargo RUSTUP_HOME=/work/.rustup CI=true III_TELEMETRY_ENABLED=false
export PATH=/work/bin:/work/.cargo/bin:/usr/local/go/bin:/opt/node22/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin
for v in SSL_CERT_FILE CARGO_HTTP_CAINFO NODE_EXTRA_CA_CERTS GIT_SSL_CAINFO CURL_CA_BUNDLE PIP_CERT REQUESTS_CA_BUNDLE; do export $v=/work/ca/ca.crt; done
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 RUSTC_WRAPPER=/work/bin/sccache SCCACHE_DIR=/work/.sccache SCCACHE_CACHE_SIZE=14G
export COREPACK_HOME=/work/.corepack COREPACK_ENABLE_DOWNLOAD_PROMPT=0 npm_config_cache=/work/.npm UV_CACHE_DIR=/work/.uv GOPATH=/work/go GOCACHE=/work/.gocache
export PLAYWRIGHT_BROWSERS_PATH=${PLAYWRIGHT_BROWSERS_PATH:-/opt/pw-browsers}
