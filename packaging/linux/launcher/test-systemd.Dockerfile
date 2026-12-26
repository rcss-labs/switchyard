# For test-systemd.sh: systemd as the first process and dbus-broker as the session bus.
FROM ubuntu:resolute-20261123
RUN apt-get update \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      systemd systemd-sysv libpam-systemd dbus dbus-user-session dbus-broker libglib2.0-bin \
 && rm -rf /var/lib/apt/lists/* \
 && userdel --remove ubuntu \
 && useradd --create-home --uid 1000 owner
STOPSIGNAL SIGRTMIN+3
HEALTHCHECK --interval=5s CMD systemctl is-system-running --wait || systemctl is-system-running | grep -q degraded
CMD ["/sbin/init"]
