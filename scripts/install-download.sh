#!/bin/sh
# Adds the downloaded Amboso to the app launcher of this user. Run it again with a newer
# download to update. Afterwards the unpacked folder can be deleted.
set -eu
cd "$(dirname "$0")"
bin="$HOME/.local/bin"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
mkdir -p "$bin" "$data/applications" "$data/icons/hicolor/scalable/apps"
# A new file instead of overwriting, so a running Amboso does not get in the way.
cp amboso "$bin/amboso.new"
mv "$bin/amboso.new" "$bin/amboso"
cp app.svg "$data/icons/hicolor/scalable/apps/amboso.svg"
cat > "$data/applications/amboso.desktop" <<END
[Desktop Entry]
Type=Application
Name=Amboso
Comment=Forgejo notifications, pull requests and issues
Comment[de]=Benachrichtigungen, Pull Requests und Issues aus Forgejo
Exec="$bin/amboso"
Icon=amboso
Categories=Development;RevisionControl;
StartupWMClass=amboso
END
echo "Installed: $bin/amboso"
