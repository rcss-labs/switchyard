# The one image of scripts/servers-real.sh: an sshd, a jump host, Switchyard's Core and the
# computer of an agent are all containers of it, told apart by what is started in them.
FROM ubuntu:resolute-20261123
RUN apt-get update \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      openssh-server openssh-client git python3 ca-certificates \
 && rm -rf /var/lib/apt/lists/* /etc/ssh/ssh_host_* \
 && userdel -r ubuntu \
 && useradd -m -s /bin/bash -u 1000 tester \
 && install -d -m 700 -o tester -g tester /run/sy \
 && install -d /run/sshd /opt/sy
COPY server-start.sh core-start.sh secret-tool /opt/sy/
RUN chmod 755 /opt/sy/*
USER tester
WORKDIR /home/tester
# What a healthy container is differs by what runs in it; the script waits for each itself.
HEALTHCHECK NONE
CMD ["sleep", "infinity"]
