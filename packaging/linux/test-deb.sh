#!/usr/bin/env bash
#
# Installs a .deb in a throwaway container, checks it and removes it again.

set -euo pipefail

if [[ ${1:-} == --help || $# -ne 1 ]]; then
    echo "Usage: test-deb.sh PACKAGE.deb   (container only: installs system packages)"
    [[ ${1:-} == --help ]] && exit 0
    exit 2
fi
if [[ $EUID -ne 0 || ${SWITCHYARD_DEB_TEST:-} != container ]]; then
    echo "test-deb.sh: run as root in a container with SWITCHYARD_DEB_TEST=container" >&2
    exit 1
fi

export DEBIAN_FRONTEND=noninteractive
package="$(realpath "$1")"
name="$(dpkg-deb --field "$package" Package)"
apt-get update -q
apt-get install -y -q --no-install-recommends systemd "$package"

for program in switchyard switchyard-core yard; do
    command -v "$program"
    if ldd "$(command -v "$program")" | grep "not found"; then
        echo "test-deb.sh: $program has missing libraries" >&2
        exit 1
    fi
done
test -f /usr/share/applications/com.rcsslabs.switchyard.desktop
XDG_RUNTIME_DIR="$(mktemp -d)"
export XDG_RUNTIME_DIR
test -x /usr/lib/switchyard/runner/switchyard-runner-linux-amd64
test "switchyard-$(cat /usr/lib/switchyard/desktop)" = "$name"
test -f /usr/share/polkit-1/actions/com.rcsslabs.switchyard.update.policy
command -v pkexec systemd-run
# Refuses files that are not a signed release.
if /usr/lib/switchyard/switchyard-update-helper /etc/hostname /etc/hostname "$package"; then
    echo "test-deb.sh: the update helper accepted an unsigned package" >&2
    exit 1
fi
test -x /usr/lib/switchyard/runner/switchyard-runner-linux-arm64
systemd-analyze --user verify /usr/lib/systemd/user/switchyard-core.service
# These stop a user service from starting on Ubuntu; a container cannot show that.
if grep -E '^(Protect|Private|LockPersonality|NoNewPrivileges|Restrict|SystemCall)' /usr/lib/systemd/user/switchyard-core.service; then
    echo "test-deb.sh: the service has sandboxing options that a user service cannot use" >&2
    exit 1
fi
# The desktop search helper: one file of this desktop, and the other desktop's file absent.
launcher=/usr/lib/switchyard/switchyard-launcher
service=/usr/share/dbus-1/services/com.rcsslabs.switchyard.Launcher.service
test -x "$launcher"
if ldd "$launcher" | grep "not found"; then
    echo "test-deb.sh: switchyard-launcher has missing libraries" >&2
    exit 1
fi
test -f "$service"
test -x "$(sed -n 's/^Exec=//p' "$service")"
bus_name="$(sed -n 's/^Name=//p' "$service")"
test "$bus_name" = com.rcsslabs.switchyard.Launcher
apt-get install -y -q --no-install-recommends desktop-file-utils
krunner=/usr/share/krunner/dbusplugins/com.rcsslabs.switchyard.desktop
provider=/usr/share/gnome-shell/search-providers/com.rcsslabs.switchyard.search-provider.ini
case "$(cat /usr/lib/switchyard/desktop)" in
    kde)
        test -f "$krunner"
        test ! -e "$provider"
        desktop-file-validate "$krunner"
        test "$(sed -n 's/^X-Plasma-DBusRunner-Service=//p' "$krunner")" = "$bus_name"
        ;;
    gnome)
        test -f "$provider"
        test ! -e "$krunner"
        grep -qx '\[Shell Search Provider\]' "$provider"
        grep -qx 'DesktopId=com.rcsslabs.switchyard.desktop' "$provider"
        grep -qx "BusName=$bus_name" "$provider"
        grep -qx 'ObjectPath=/search' "$provider"
        grep -qx 'Version=2' "$provider"
        ;;
esac
# The app's own desktop file stays as it is: no MimeType and no %u.
if grep -qE 'MimeType|%u' /usr/share/applications/com.rcsslabs.switchyard.desktop; then
    echo "test-deb.sh: the app's desktop file must not declare MimeType or %u" >&2
    exit 1
fi

apt-get remove -y -q "$name"
if [[ -e /usr/bin/switchyard-core || -e /usr/lib/systemd/user/switchyard-core.service || -e /usr/lib/switchyard ]]; then
    echo "test-deb.sh: files left behind after removal" >&2
    exit 1
fi
if [[ -e $service || -e $krunner || -e $provider ]]; then
    echo "test-deb.sh: search helper files left behind after removal" >&2
    exit 1
fi
echo "test-deb.sh: passed"
