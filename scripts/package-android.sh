#!/bin/sh
# Puts the Android download of a release into `dist`. AMBOSO_ANDROID_KEY names the file with the key
# of the published app, see `android/app/build.gradle.kts`.
set -eu
cd "$(dirname "$0")/.."
: "${ANDROID_HOME:?Set ANDROID_HOME to the folder of the Android SDK}"
: "${AMBOSO_ANDROID_KEY:?Without the key of the published app no phone takes it as an update}"
(cd android && ./gradlew :app:assembleRelease)
mkdir -p dist
cp android/app/build/outputs/apk/release/app-release.apk dist/amboso-android.apk
ls -lh dist/amboso-android.apk
