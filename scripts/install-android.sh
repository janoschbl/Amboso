#!/bin/sh
# Builds the Android app and installs it on the phone that adb sees.
# Needs the Android SDK with NDK 27.1.12297006, a JDK 21 or newer, and
# `rustup target add aarch64-linux-android`.
set -eu
cd "$(dirname "$0")/../android"
: "${ANDROID_HOME:?Set ANDROID_HOME to the folder of the Android SDK}"
./gradlew :app:assembleRelease
apk=app/build/outputs/apk/release/app-release.apk
"$ANDROID_HOME/platform-tools/adb" install -r "$apk"
echo "Installed: $PWD/$apk"
