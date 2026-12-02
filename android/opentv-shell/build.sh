#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BUILD_DIR="$SCRIPT_DIR/build"
DIST_DIR="$SCRIPT_DIR/dist"
APK_OUT="$DIST_DIR/opentv-shell.apk"

# Auto-locate Java 17+
if [ -x "/opt/homebrew/opt/openjdk@17/bin/javac" ]; then
    export JAVA_HOME="/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home"
    export PATH="/opt/homebrew/opt/openjdk@17/bin:$PATH"
elif [ -x "/opt/homebrew/opt/openjdk/bin/javac" ]; then
    export JAVA_HOME="/opt/homebrew/opt/openjdk/libexec/openjdk.jdk/Contents/Home"
    export PATH="/opt/homebrew/opt/openjdk/bin:$PATH"
fi

# Auto-locate Android SDK
SDK_ROOT="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
if [ -z "$SDK_ROOT" ]; then
    for cand in \
        "/opt/homebrew/share/android-commandlinetools" \
        "$HOME/Library/Android/sdk" \
        "$HOME/Android/Sdk" \
        "/usr/local/lib/android/sdk" \
        "/usr/local/share/android-commandlinetools"; do
        if [ -d "$cand/build-tools" ]; then
            SDK_ROOT="$cand"
            break
        fi
    done
fi

if [ -z "$SDK_ROOT" ] || [ ! -d "$SDK_ROOT/build-tools" ]; then
    echo "Error: Android SDK not found. Set ANDROID_HOME or install android-commandlinetools." >&2
    exit 1
fi

BUILD_TOOLS="$(ls -d "$SDK_ROOT"/build-tools/* | sort -V | tail -n 1)"
PLATFORM_DIR="$(ls -d "$SDK_ROOT"/platforms/android-* | sort -V | tail -n 1)"
ANDROID_JAR="$PLATFORM_DIR/android.jar"

rm -rf "$BUILD_DIR"
mkdir -p "$BUILD_DIR/classes" "$BUILD_DIR/gen" "$BUILD_DIR/dex" "$BUILD_DIR/res_compiled" "$DIST_DIR"

echo "[OpenTV APK] Using SDK: $SDK_ROOT"
echo "[OpenTV APK] Compiling resources with aapt2..."
"$BUILD_TOOLS/aapt2" compile --dir "$SCRIPT_DIR/res" -o "$BUILD_DIR/res.zip"
ASSETS_ARGS=()
if [ -d "$SCRIPT_DIR/assets" ]; then
    ASSETS_ARGS=(-A "$SCRIPT_DIR/assets")
fi
VERSION_ARGS=()
if [ -n "${OPENTV_VERSION_NAME:-}" ]; then
    VERSION_ARGS+=(--version-name "$OPENTV_VERSION_NAME")
fi
if [ -n "${OPENTV_VERSION_CODE:-}" ]; then
    VERSION_ARGS+=(--version-code "$OPENTV_VERSION_CODE")
fi
"$BUILD_TOOLS/aapt2" link \
    -o "$BUILD_DIR/unsigned.apk" \
    -I "$ANDROID_JAR" \
    --manifest "$SCRIPT_DIR/AndroidManifest.xml" \
    --java "$BUILD_DIR/gen" \
    ${VERSION_ARGS[@]+"${VERSION_ARGS[@]}"} \
    ${ASSETS_ARGS[@]+"${ASSETS_ARGS[@]}"} \
    "$BUILD_DIR/res.zip"

echo "[OpenTV APK] Compiling Java sources..."
javac --release 8 -cp "$ANDROID_JAR" -d "$BUILD_DIR/classes" \
    "$BUILD_DIR/gen/org/opentv/shell/R.java" \
    "$SCRIPT_DIR/src/org/opentv/shell/"*.java

echo "[OpenTV APK] Packaging DEX bytecode with d8..."
"$BUILD_TOOLS/d8" \
    --min-api 21 \
    --lib "$ANDROID_JAR" \
    --output "$BUILD_DIR/dex" \
    $(find "$BUILD_DIR/classes" -name "*.class")

echo "[OpenTV APK] Adding classes.dex to APK..."
cp "$BUILD_DIR/unsigned.apk" "$BUILD_DIR/unaligned.apk"
(cd "$BUILD_DIR/dex" && zip -q -u "$BUILD_DIR/unaligned.apk" classes.dex)

echo "[OpenTV APK] Aligning APK..."
"$BUILD_TOOLS/zipalign" -f 4 "$BUILD_DIR/unaligned.apk" "$BUILD_DIR/aligned.apk"

KEYSTORE_DIR="$HOME/.opentv"
mkdir -p "$KEYSTORE_DIR"

# Load local persistent release signing config if present and not overridden by CI env
if [ -z "${OPENTV_KEYSTORE_B64:-}" ] && [ -z "${OPENTV_KEYSTORE:-}" ] && [ -f "$KEYSTORE_DIR/release.env" ]; then
    # shellcheck disable=SC1090
    source "$KEYSTORE_DIR/release.env"
fi

KEYSTORE_ALIAS="${OPENTV_KEY_ALIAS:-opentv}"
KEYSTORE_PASS="${OPENTV_KEYSTORE_PASS:-opentv123}"
KEY_PASS="${OPENTV_KEY_PASS:-$KEYSTORE_PASS}"

if [ -n "${OPENTV_KEYSTORE_B64:-}" ]; then
    KEYSTORE="$BUILD_DIR/release.keystore"
    printf '%s' "$OPENTV_KEYSTORE_B64" | base64 --decode > "$KEYSTORE" 2>/dev/null \
        || printf '%s' "$OPENTV_KEYSTORE_B64" | base64 -D > "$KEYSTORE"
    echo "[OpenTV APK] Signing APK with persistent release keystore (env)..."
elif [ -n "${OPENTV_KEYSTORE:-}" ] && [ -f "$OPENTV_KEYSTORE" ]; then
    KEYSTORE="$OPENTV_KEYSTORE"
    echo "[OpenTV APK] Signing APK with persistent release keystore ($KEYSTORE)..."
else
    KEYSTORE="$KEYSTORE_DIR/debug.keystore"
    if [ ! -f "$KEYSTORE" ]; then
        keytool -genkeypair -v -keystore "$KEYSTORE" \
            -storepass "$KEYSTORE_PASS" -keypass "$KEY_PASS" \
            -alias "$KEYSTORE_ALIAS" -keyalg RSA -keysize 2048 -validity 10000 \
            -dname "CN=OpenTV, OU=OS, O=OpenTV, L=LivingRoom, S=TV, C=US" >/dev/null 2>&1
    fi
    echo "[OpenTV APK] Signing APK with local debug keystore..."
fi

"$BUILD_TOOLS/apksigner" sign \
    --ks "$KEYSTORE" \
    --ks-key-alias "$KEYSTORE_ALIAS" \
    --ks-pass "pass:$KEYSTORE_PASS" \
    --key-pass "pass:$KEY_PASS" \
    --out "$APK_OUT" \
    "$BUILD_DIR/aligned.apk"

SIZE_KB=$(( $(stat -f%z "$APK_OUT" 2>/dev/null || stat -c%s "$APK_OUT") / 1024 ))
echo "✓ Built $APK_OUT (${SIZE_KB} KB — works on all Android TV / Fire TV sticks, GLES 2.0+!)"
