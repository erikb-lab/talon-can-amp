#!/bin/bash
# Prints the licences of all libraries in the Android app, to go with a ready-made APK.
set -euo pipefail
cd "$(dirname "$0")/.."
echo "Talon Amp (https://github.com/erikb-lab/talon-can-amp) is MIT licensed and contains these libraries."
echo "Their source code, including that of the MPL-2.0 ones, is at the address given with each."
echo "Those without a licence text of their own are used under Apache-2.0, whose text comes with many others here."
used=$(cargo tree --target aarch64-linux-android -e normal --prefix none --format '{p}' | awk '{print $1" "substr($2,2)}' | sort -u)
cargo metadata --format-version 1 --filter-platform aarch64-linux-android |
  jq -r '.packages[] | select(.source) | [.name, .version, .license // "see below", .manifest_path] | @tsv' |
  while IFS=$'\t' read -r name version licence manifest; do
    grep -qxF "$name $version" <<<"$used" || continue
    printf '\n======== %s %s\n%s\nhttps://crates.io/crates/%s/%s\n' "$name" "$version" "$licence" "$name" "$version"
    find "$(dirname "$manifest")" -maxdepth 1 -type f \( -iname 'licen[cs]e*' -o -iname 'copying*' -o -iname 'notice*' \) | sort |
      while read -r file; do printf '\n-- %s\n' "$(basename "$file")"; cat "$file"; done
  done
printf '\n======== Ubuntu Sans font\n'
cat assets/UbuntuSans-LICENCE.txt
