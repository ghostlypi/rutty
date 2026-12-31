#!/bin/sh
# Installs a package as a user would, in a clean system of its kind, and starts what is in it:
# packaging/try.sh FILE, as root in a throwaway container.
set -eu
f=$(realpath "$1")
case $f in
  *.rpm) dnf -y -q install "$f" > /dev/null; dnf -q repoquery --installed --requires rutty > /dev/null ;;
  *.deb) export DEBIAN_FRONTEND=noninteractive; apt-get -qq update; apt-get -qq -y install "$f" > /dev/null 2>&1 || apt-get -y install "$f" ;;
  *.tar.gz) mkdir -p /opt/rutty; tar xf "$f" -C /opt/rutty --strip-components=1; PATH=/opt/rutty/bin:$PATH; at=/opt/rutty ;;
esac
at=${at:-/usr}
rutty --version
rutty-view --version
"$at/lib/rutty/zellij" --version
# Everything it loads while running must have come along, except for the .tar.gz.
[ "$at" != /usr ] || for l in libvulkan.so.1 libwayland-client.so.0 libxkbcommon.so.0 libfontconfig.so.1 libsystemd.so.0; do
  ldconfig -p | grep -q "$l " || { echo "missing: $l" >&2; exit 1; }
done
echo "fine: $(basename "$f") on $(. /etc/os-release; echo "$PRETTY_NAME")"
