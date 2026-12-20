#!/usr/bin/env bash
set -eu
cd "$(dirname "$0")/.."
export ANDROID_NDK_HOME="${ANDROID_NDK_HOME:-$1/ndk/27.3.13750724}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
export CARGO_PROFILE_MOBILE_BUILD_OVERRIDE_OPT_LEVEL=0
for abi in ${HAYATE_ABIS:-x86_64 arm64-v8a}; do
    case "$abi" in
        arm64-v8a) target=aarch64-linux-android ;;
        x86_64) target=x86_64-linux-android ;;
        *) exit 1 ;;
    esac
    cargo ndk --platform 26 -t "$abi" rustc --locked --lib --profile mobile --crate-type cdylib -- -C link-arg=-Wl,-z,max-page-size=16384
    install -Dm755 "$CARGO_TARGET_DIR/$target/mobile/libhayate.so" "android/app/build/rust/$abi/libhayate.so"
done
