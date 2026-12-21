#!/usr/bin/env bash
# Fake agent for tests: records its environment, arguments and input, and shows a Claude-style
# permission dialog when told "prompt <command>".
mkdir -p .switchyard
env | sort > .switchyard/env.log
printf '%s\n' "$@" > .switchyard/argv.log
# Like Claude, leave a transcript once there is a conversation; tests keep it under the scratch
# root's home so nothing touches the real home directory.
conv=""; resumed=""
args=("$@")
for ((i = 0; i < ${#args[@]}; i++)); do
  [[ "${args[i]}" == "--session-id" ]] && conv="${args[i+1]}"
  [[ "${args[i]}" == "--resume" ]] && { conv="${args[i+1]}"; resumed=1; }
done
if [[ -n "$conv" ]]; then
  # Only inside a test's own home (scratch and worktree paths live under <home>/switchyard).
  if [[ "$PWD" == */switchyard/* ]]; then
    base="${PWD%%/switchyard/*}"
    mkdir -p "$base/.claude/projects/fake" && echo '{}' > "$base/.claude/projects/fake/$conv.jsonl"
  fi
fi
echo "agent ready${resumed:+ (resumed $conv)}"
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
