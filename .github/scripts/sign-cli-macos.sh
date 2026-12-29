#!/usr/bin/env bash
# Signs a macOS command-line binary with the Developer ID (hardened runtime,
# secure timestamp) and has Apple notarize it, when the Apple secrets are
# set. A bare binary can't carry a stapled ticket; Gatekeeper looks the
# notarization up online the first time it runs.
#
# Usage: sign-cli-macos.sh path/to/hermetic
set -euo pipefail
bin="$1"

if [ -z "${APPLE_CERTIFICATE:-}" ]; then
  echo "::warning::No Apple signing secrets: $bin is not signed."
  exit 0
fi

# A throwaway keychain holding only the certificate.
keychain="$RUNNER_TEMP/signing.keychain-db"
keychain_password="$(openssl rand -hex 16)"
trap 'security delete-keychain "$keychain" 2>/dev/null || true; rm -f "$RUNNER_TEMP/cert.p12" "$RUNNER_TEMP/notarize.zip"' EXIT
printf '%s' "$APPLE_CERTIFICATE" | base64 --decode > "$RUNNER_TEMP/cert.p12"
security create-keychain -p "$keychain_password" "$keychain"
security set-keychain-settings -lut 3600 "$keychain"
security unlock-keychain -p "$keychain_password" "$keychain"
security import "$RUNNER_TEMP/cert.p12" -k "$keychain" -P "$APPLE_CERTIFICATE_PASSWORD" -T /usr/bin/codesign > /dev/null
security set-key-partition-list -S apple-tool:,apple: -s -k "$keychain_password" "$keychain" > /dev/null
# shellcheck disable=SC2046 # the existing keychains, one word each
security list-keychains -d user -s "$keychain" $(security list-keychains -d user | tr -d '"')

codesign --force --options runtime --timestamp --keychain "$keychain" \
  --sign "$APPLE_SIGNING_IDENTITY" "$bin"
codesign --verify --strict --verbose=2 "$bin"

ditto -c -k --keepParent "$bin" "$RUNNER_TEMP/notarize.zip"
result=$(xcrun notarytool submit "$RUNNER_TEMP/notarize.zip" \
  --apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" --team-id "$APPLE_TEAM_ID" \
  --wait --output-format json)
status=$(jq -r .status <<< "$result")
echo "Notarization: $status ($(jq -r .id <<< "$result"))"
if [ "$status" != "Accepted" ]; then
  echo "::error::Apple did not accept $bin for notarization: $status"
  exit 1
fi
