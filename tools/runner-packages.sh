#!/usr/bin/env bash
# Hosted synthetic tests only. Use the signed package indexes already on
# the runner. Only refresh when the mirror has retired an indexed package.
set -euo pipefail
[[ "$GITHUB_ACTIONS" == true && "$RUNNER_OS" == Linux ]]
packages=(fonts-wqy-zenhei)
case "$1" in
  frames) packages+=(mesa-vulkan-drivers imagemagick) ;;
  projection|smoke|handoff) packages+=(mesa-vulkan-drivers) ;;
  ui|tryout|matrix|mixed|soak|archive|sheets|dense|pacing|paired|lanes|packet|relay) ;;
  *) echo "Unknown runner setup" >&2; exit 2 ;;
esac
opts=(-o Acquire::http::Timeout=15 -o Acquire::https::Timeout=15 -o Acquire::Retries=1)
if ! sudo apt-get "${opts[@]}" install -y --no-install-recommends "${packages[@]}"; then
  sudo apt-get "${opts[@]}" update -qq
  sudo apt-get "${opts[@]}" -o Acquire::Retries=3 install -y --no-install-recommends "${packages[@]}"
fi
test -s /usr/share/fonts/truetype/wqy/wqy-zenhei.ttc
