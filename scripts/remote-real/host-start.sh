#!/usr/bin/env bash
# The remote computer. Runs as root in the container; the agent user is `dev`.
set -euo pipefail
ssh-keygen -A >/dev/null
install -d -m 700 -o dev -g dev /home/dev/.ssh
install -m 600 -o dev -g dev /rr-key.pub /home/dev/.ssh/authorized_keys
# The CLIs find the stand-in through the environment sshd gives every session, so a made-up key
# and a made-up address are all they hold.
cat > /etc/ssh/sshd_config.d/rr.conf <<C
PasswordAuthentication no
PermitRootLogin no
AllowUsers dev
SetEnv ANTHROPIC_BASE_URL=http://sy-rr-api:8080 ANTHROPIC_API_KEY=sk-ant-api03-made-up-for-the-test-0000000000000000 OPENAI_BASE_URL=http://sy-rr-api:8080/v1 OPENAI_API_KEY=sk-made-up-for-the-test DISABLE_AUTOUPDATER=1 CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1
C
ln -sf /opt/sy/switchyard-runner /usr/local/bin/switchyard-runner
install -d -o dev -g dev /home/dev/.local/bin
ln -sf /opt/sy/switchyard-runner /home/dev/.local/bin/switchyard-runner
ln -sf /opt/sy/switchyard-runner /home/dev/.local/bin/yard
chown -R dev:dev /home/dev/.local
su dev -c 'git config --global user.email test@example.com; git config --global user.name test; git config --global init.defaultBranch main'
touch /tmp/host-ready
exec /usr/sbin/sshd -D -e
