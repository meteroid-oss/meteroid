#!/usr/bin/env bash
# Fails when a crate meant to stay off the network can reach a network client: its code could
# then call another service, and a caller holding a transaction would wait on it.
#
# The workspace-hack is pruned: it only unifies features, and a crate can't `use` what it does
# not depend on itself.
set -euo pipefail
cd "$(dirname "$0")/../.."

# Crates that must never reach a network client.
PURE_CRATES="meteroid-domain meteroid-tax-core"

# Clients for HTTP, gRPC, SMTP, OAuth, DNS and telemetry export, and our crates that wrap them.
NETWORK_CRATES="reqwest reqwest-middleware hyper hyper-util hyper-rustls h2 tonic lettre oauth2
oauth2-reqwest hickory-resolver opentelemetry-otlp egress-http egress-guard http-client-tracing
meteroid-tax meteroid-oauth meteroid-mailer"

status=0
for crate in $PURE_CRATES; do
  reachable=$(cargo tree -p "$crate" -e normal --target all --prune workspace-hack --prefix none |
    awk '{print $1}' | sort -u)
  for network in $NETWORK_CRATES; do
    if grep -qx "$network" <<<"$reachable"; then
      echo "::error::$crate reaches $network; find the path with: cargo tree -p $crate -e normal --prune workspace-hack -i $network"
      status=1
    fi
  done
done

if [[ $status -eq 0 ]]; then
  echo "✅ $PURE_CRATES reach no network crate."
fi
exit $status
