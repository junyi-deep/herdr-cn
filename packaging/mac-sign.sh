#!/bin/bash
# The Core binary retains its upstream Developer ID. Our own helper and the
# outer app are signed inside-out. A configured identity requires notarization.
set -euo pipefail
app=$1
if [[ -z ${APPLE_CERTIFICATE_P12:-} && -z ${APPLE_API_KEY:-} ]]; then
    codesign --force --sign - "$app/Contents/MacOS/herdr-cn-report"
    codesign --force --sign - "$app"
    codesign --verify --deep --strict "$app"
    exit
fi
: "${APPLE_API_KEY:?missing Apple notarization key}"
: "${APPLE_API_KEY_ID:?missing Apple key ID}"
: "${APPLE_API_ISSUER:?missing Apple issuer}"
: "${APPLE_CERTIFICATE_P12:?missing Apple certificate}"
umask 077
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
printf '%s' "$APPLE_API_KEY" > "$work/key.p8"
auth=(--key "$work/key.p8" --key-id "$APPLE_API_KEY_ID" --issuer "$APPLE_API_ISSUER")
if [[ $app == *.dmg ]]; then
    bash scripts/mac-sign "$app"
    archive=$app
else
    bash scripts/mac-sign "$app/Contents/MacOS/herdr-cn-report"
    bash scripts/mac-sign "$app"
    archive="$work/app.zip"
    ditto -c -k --keepParent "$app" "$archive"
fi
xcrun notarytool submit "$archive" "${auth[@]}" --wait --timeout 30m --output-format json > "$work/response.json"
jq -e '.status=="Accepted"' "$work/response.json" || { cat "$work/response.json"; exit 1; }
xcrun stapler staple "$app"
xcrun stapler validate "$app"
codesign --verify --deep --strict "$app"
