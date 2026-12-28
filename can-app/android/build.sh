#!/bin/bash
# Builds the Android app: ./build.sh [--install]
# Needs the Android SDK (platform 34 or later, build-tools) with an NDK, a JDK, and
# rustup target add aarch64-linux-android. No Gradle.
# Signs with your debug key, or KEYSTORE=file KEYSTORE_PASS=... KEY_ALIAS=...
set -euo pipefail
cd "$(dirname "$0")"
SDK=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Android/Sdk}}
last() { ls -d "$1"/* 2>/dev/null | sort -V | tail -1; }
TOOLS=$(last "$SDK/build-tools"); NDK=${ANDROID_NDK_HOME:-$(last "$SDK/ndk")}; JAR=$(last "$SDK/platforms")/android.jar
BIN=$(ls -d "$NDK"/toolchains/llvm/prebuilt/*/bin)
OUT=../target/android; mkdir -p "$OUT"/{classes,apk/lib/arm64-v8a}

export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=$BIN/aarch64-linux-android29-clang
# Keeps the folder names of this PC out of the app.
ROOT=$(realpath ..); CRATES=${CARGO_HOME:-$HOME/.cargo}
CARGO_ENCODED_RUSTFLAGS=$(printf -- '--remap-path-prefix=%s=\x1f--remap-path-prefix=%s=cargo' "$ROOT/" "$CRATES") \
  cargo build --release --lib --target aarch64-linux-android
cp ../target/aarch64-linux-android/release/libtalon_amp.so "$OUT/apk/lib/arm64-v8a/"

"$TOOLS/aapt2" compile --dir res -o "$OUT/res.zip"
"$TOOLS/aapt2" link -o "$OUT/base.apk" -I "$JAR" --manifest AndroidManifest.xml --java "$OUT/gen" --auto-add-overlay \
  --min-sdk-version 29 --target-sdk-version 34 --version-code "${VERSION_CODE:-1}" --version-name 0.1.0 ${DEBUG:+--debug-mode} "$OUT/res.zip"
rm -rf "$OUT/classes"/*
javac -nowarn --release 17 -cp "$JAR" -d "$OUT/classes" $(find java "$OUT/gen" -name '*.java') 2>&1 | grep -v "^Note:" || true
"$TOOLS/d8" --release --min-api 29 --lib "$JAR" --output "$OUT/apk" $(find "$OUT/classes" -name '*.class')
cp "$OUT/base.apk" "$OUT/unaligned.apk"
(cd "$OUT/apk" && zip -q ../unaligned.apk classes.dex && zip -q -0 ../unaligned.apk lib/arm64-v8a/libtalon_amp.so)
"$TOOLS/zipalign" -f -P 16 4 "$OUT/unaligned.apk" "$OUT/aligned.apk"
"$TOOLS/apksigner" sign --ks "${KEYSTORE:-$HOME/.android/debug.keystore}" --ks-pass "pass:${KEYSTORE_PASS:-android}" \
  --ks-key-alias "${KEY_ALIAS:-androiddebugkey}" --out "$OUT/talon-amp.apk" "$OUT/aligned.apk"
echo "ok $(realpath "$OUT/talon-amp.apk")"
if [[ "${1:-}" == --install ]]; then adb install -r "$OUT/talon-amp.apk"; fi
