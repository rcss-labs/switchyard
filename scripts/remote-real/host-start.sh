#!/usr/bin/env bash
# The remote computer. Runs as root in the container; the agent user is `dev`.
set -euo pipefail
ssh-keygen -A >/dev/null
u="$(id -u dev)"
install -d -m 700 -o dev -g dev /home/dev/.ssh
install -m 600 -o dev -g dev /rr-key.pub /home/dev/.ssh/authorized_keys
# The CLIs find the stand-in through the environment sshd gives every session, so a made-up key
# and a made-up address are all they hold. XDG_RUNTIME_DIR comes from systemd on a real host; the
# Runner keeps its sockets there.
cat > /etc/ssh/sshd_config.d/rr.conf <<C
PasswordAuthentication no
PermitRootLogin no
AllowUsers dev
SetEnv XDG_RUNTIME_DIR=/run/user/$u ANTHROPIC_BASE_URL=http://sy-rr-api:8080 ANTHROPIC_API_KEY=sk-ant-api03-made-up-for-the-test-0000000000000000 OPENAI_BASE_URL=http://sy-rr-api:8080/v1 OPENAI_API_KEY=sk-made-up-for-the-test DISABLE_AUTOUPDATER=1 CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1
C
ln -sf /opt/sy/switchyard-runner /usr/local/bin/switchyard-runner
install -d -o dev -g dev /home/dev/.local/bin
ln -sf /opt/sy/switchyard-runner /home/dev/.local/bin/switchyard-runner
ln -sf /opt/sy/switchyard-runner /home/dev/.local/bin/yard
chown -R dev:dev /home/dev/.local
su dev -c 'git config --global user.email test@example.com; git config --global user.name test; git config --global init.defaultBranch main'
# Codex 0.163 ignores OPENAI_BASE_URL and cannot log in with a made-up key at its first screen, so
# its stand-in is a four-line shim ahead of the real codex on the owner's PATH. Everything it
# starts is the real program. (Claude Code takes ANTHROPIC_BASE_URL from the environment above.)
install -d -o dev -g dev /home/dev/shim
cat > /home/dev/shim/codex <<'SH'
#!/bin/sh
# Core's own arguments reach the real codex untouched.
# A model the stand-in can drive with the plain shell tool (the default model of 0.163 only
# takes its own code-mode tool).
exec /usr/local/bin/codex -c 'openai_base_url="http://sy-rr-api:8080/v1"' -c 'model="stub-model"' "$@"
SH
chmod 755 /home/dev/shim/codex; chown dev:dev /home/dev/shim/codex
for f in .profile .bashrc; do
  { echo 'export PATH="$HOME/shim:$PATH"'; cat /home/dev/$f 2>/dev/null; } > /tmp/$f.new
  install -m 644 -o dev -g dev /tmp/$f.new /home/dev/$f
done
su dev -c 'python3 /rr/seed-claude.py'
su dev -c 'echo sk-made-up-for-the-test | codex login --with-api-key' >/dev/null 2>&1
# Decoys at the places of a real host that an agent must not reach.
install -d -m 700 -o dev -g dev "/run/user/$u" "/run/user/$u/gnupg" /home/dev/.aws /home/dev/other
for decoy in "/run/user/$u/gnupg/secret" /home/dev/.aws/credentials /home/dev/.netrc /home/dev/.git-credentials; do
  echo made-up > "$decoy"; chown dev:dev "$decoy"; chmod 600 "$decoy"
done
printf '#!/bin/sh\necho a made-up secret\n' > /usr/bin/secret-tool; chmod 755 /usr/bin/secret-tool
for sock in "/run/user/$u/bus" "/run/user/$u/openssh_agent" /run/docker.sock; do
  socat "UNIX-LISTEN:$sock,fork,mode=666" /dev/null &
done
touch /tmp/host-ready
exec /usr/sbin/sshd -D -e
