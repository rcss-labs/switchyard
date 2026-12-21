#!/usr/bin/env bash
# Fake agent for tests: records its environment, arguments and input, and shows a Claude-style
# permission dialog when told "prompt <command>".
mkdir -p .switchyard
env | sort > .switchyard/env.log
printf '%s\n' "$@" > .switchyard/argv.log
echo "agent ready"
while IFS= read -r line; do
  echo "$line" >> .switchyard/stdin.log
  if [[ "$line" == "prompt "* ]]; then
    printf '\nBash command\n\n  %s\n\nDo you want to proceed?\n❯ 1. Yes\n  2. No, and tell Claude what to do differently (esc)\n' "${line#prompt }"
    IFS= read -r -n1 key
    echo "$key" >> .switchyard/keys.log
    echo "key: $key"
  fi
  if [[ "$line" == exit ]]; then exit 0; fi
  if [[ "$line" == crash ]]; then exit 3; fi
done
