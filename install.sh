#!/usr/bin/env bash
# Builds La Belle Lucie and adds it to your app launcher (current user only).
set -euo pipefail
cd "$(dirname "$0")"
cargo build --release
data="${XDG_DATA_HOME:-$HOME/.local/share}"
install -Dm755 target/release/lucie "$HOME/.local/bin/lucie"
install -Dm644 assets/lucie.svg "$data/icons/hicolor/scalable/apps/lucie.svg"
mkdir -p "$data/applications"
cat > "$data/applications/lucie.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=La Belle Lucie
Comment=La Belle Lucie, the fan patience
Exec="$HOME/.local/bin/lucie"
Icon=lucie
Categories=Game;CardGame;
StartupWMClass=lucie
EOF
echo "Installed. Run 'lucie' or find it in your launcher."
