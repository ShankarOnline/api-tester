#!/usr/bin/env bash
# Hands the Apple signing secrets to the Tauri build of the macOS app, when
# they are set: it is then signed with the Developer ID and notarized.
# Without them the app is only ad-hoc signed (it opens with right-click, Open).
#
# The secrets go into $GITHUB_ENV only when they are all there: Tauri tries
# to import a certificate, or to notarize, as soon as the variables exist,
# even if they are empty.
set -euo pipefail

names=(APPLE_CERTIFICATE APPLE_CERTIFICATE_PASSWORD APPLE_SIGNING_IDENTITY APPLE_ID APPLE_PASSWORD APPLE_TEAM_ID)

if [ -z "${APPLE_CERTIFICATE:-}" ]; then
  echo "APPLE_SIGNING_IDENTITY=-" >> "$GITHUB_ENV"
  echo "::warning::No Apple signing secrets: the macOS app is ad-hoc signed and not notarized."
  exit 0
fi

for name in "${names[@]}"; do
  if [ -z "${!name:-}" ]; then
    echo "::error::The secret $name is not set (some of the other Apple secrets are)."
    exit 1
  fi
done

for name in "${names[@]}"; do
  delimiter="END_${name}_$(openssl rand -hex 8)"
  {
    echo "$name<<$delimiter"
    printf '%s\n' "${!name}"
    echo "$delimiter"
  } >> "$GITHUB_ENV"
done
echo "The macOS app will be signed with the Developer ID and notarized."
