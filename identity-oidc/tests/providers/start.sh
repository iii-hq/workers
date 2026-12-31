#!/usr/bin/env bash
# Starts a sign-in provider in Docker for try.mjs: start.sh keycloak|authentik
# Needs ADMIN_PASSWORD, and for Authentik ADMIN_TOKEN, DATABASE_PASSWORD and SERVER_KEY too: made up, new each time.
set -euo pipefail

KEYCLOAK=quay.io/keycloak/keycloak:26.8.4
AUTHENTIK=ghcr.io/goauthentik/server:2026.11.1
DATABASE=postgres:16-alpine

pull() {
  for wait in 5 10 20 0; do
    docker pull -q "$1" && return
    sleep "$wait"
  done
  return 1
}

case "${1:-}" in
keycloak)
  pull "$KEYCLOAK"
  docker run -d --name provider --network host \
    -e KC_BOOTSTRAP_ADMIN_USERNAME=admin -e KC_BOOTSTRAP_ADMIN_PASSWORD="$ADMIN_PASSWORD" \
    "$KEYCLOAK" start-dev --http-host=127.0.0.1
  ;;
authentik)
  pull "$AUTHENTIK"
  pull "$DATABASE"
  docker network create provider
  docker run -d --name database --network provider \
    -e POSTGRES_DB=authentik -e POSTGRES_USER=authentik -e POSTGRES_PASSWORD="$DATABASE_PASSWORD" "$DATABASE"
  for _ in $(seq 40); do
    docker exec database pg_isready -h 127.0.0.1 -U authentik -d authentik && break
    sleep 1
  done
  settings=(
    -e AUTHENTIK_POSTGRESQL__HOST=database
    -e AUTHENTIK_POSTGRESQL__NAME=authentik
    -e AUTHENTIK_POSTGRESQL__USER=authentik
    -e AUTHENTIK_POSTGRESQL__PASSWORD="$DATABASE_PASSWORD"
    -e AUTHENTIK_SECRET_KEY="$SERVER_KEY"
    -e AUTHENTIK_BOOTSTRAP_PASSWORD="$ADMIN_PASSWORD"
    -e AUTHENTIK_BOOTSTRAP_TOKEN="$ADMIN_TOKEN"
    -e AUTHENTIK_BOOTSTRAP_EMAIL=admin@example.com
    -e AUTHENTIK_DISABLE_UPDATE_CHECK=true
    -e AUTHENTIK_ERROR_REPORTING__ENABLED=false
    -e AUTHENTIK_WEB__BASE_URL=http://127.0.0.1:9000
  )
  # Its worker sets up the database, and the server gives up meanwhile: so the server comes after it.
  docker run -d --restart unless-stopped --name helper --network provider --shm-size 512m \
    "${settings[@]}" "$AUTHENTIK" worker
  for _ in $(seq 100); do
    docker exec helper ak healthcheck >/dev/null 2>&1 && break
    sleep 3
  done
  docker run -d --restart unless-stopped --name provider --network provider --shm-size 512m \
    -p 127.0.0.1:9001:9000 "${settings[@]}" "$AUTHENTIK" server
  ;;
*)
  echo "usage: $0 keycloak|authentik" >&2
  exit 2
  ;;
esac
