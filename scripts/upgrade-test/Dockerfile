ARG BASE=ubuntu:24.04
FROM ${BASE}
ENV DEBIAN_FRONTEND=noninteractive container=docker
RUN apt-get update && apt-get install -y --no-install-recommends systemd systemd-sysv dbus dbus-user-session sudo tmux python3 curl ca-certificates procps psmisc iproute2 jq less git xvfb xauth imagemagick x11-apps \
 && rm -rf /var/lib/apt/lists/* \
 && (id ubuntu >/dev/null 2>&1 && userdel -r ubuntu || true) \
 && useradd -m -u 1000 -s /bin/bash tester && echo 'tester ALL=(ALL) NOPASSWD:ALL' > /etc/sudoers.d/tester \
 && systemctl mask getty@tty1.service systemd-logind.service 2>/dev/null; systemctl unmask systemd-logind.service
STOPSIGNAL SIGRTMIN+3
CMD ["/sbin/init"]
