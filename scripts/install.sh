#!/bin/sh
# Builds Amboso and adds it to the app launcher of this user. The program stays in
# this folder, only a link, a desktop entry and the icon go to the home folder.
set -eu
cd "$(dirname "$0")/.."
root=$(pwd)
data="${XDG_DATA_HOME:-$HOME/.local/share}"
cargo build --release -j "${JOBS:-6}"
mkdir -p dist "$HOME/.local/bin" "$data/applications" "$data/icons/hicolor/scalable/apps"
# A new file instead of overwriting, so a running Amboso does not get in the way.
cp target/release/amboso dist/amboso.new
mv dist/amboso.new dist/amboso
ln -sfn "$root/dist/amboso" "$HOME/.local/bin/amboso"
cp assets/app.svg "$data/icons/hicolor/scalable/apps/amboso.svg"
cat > "$data/applications/amboso.desktop" <<END
[Desktop Entry]
Type=Application
Name=Amboso
Comment=Forgejo notifications, pull requests and issues
Comment[de]=Benachrichtigungen, Pull Requests und Issues aus Forgejo
Exec="$root/dist/amboso"
Icon=amboso
Categories=Development;RevisionControl;
StartupWMClass=amboso
END
echo "Installed: $root/dist/amboso"
