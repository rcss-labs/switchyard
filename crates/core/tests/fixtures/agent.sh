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
# Like the real thing: the name goes into the bottom border, and a folder that was not trusted
# before gets the trust dialog first (No is preselected). Nothing here touches ~/.claude.json.
name=""
for ((i = 0; i < ${#args[@]}; i++)); do
  [[ "${args[i]}" == "-n" || "${args[i]}" == "--name" ]] && name="${args[i+1]}"
done
rule() { printf '%*s\n' 120 '' | tr ' ' "$1"; }
border() { printf '%s %s ─\n' "$(printf '%*s' 100 '' | sed 's/ /─/g')" "$name"; }
is_claude=""; for a in "${args[@]}"; do [[ "$a" == "--settings" ]] && is_claude=1; done
if [[ -n "$is_claude" && ! -f .switchyard/trusted ]]; then
  printf ' Accessing workspace:\n\n %s\n\n Quick safety check: Is this a project you created or one you trust?\n\n ❯ 1. No, exit\n   2. Yes, I trust this folder\n\n Enter to confirm · Esc to cancel\n' "$PWD"
  echo "$PWD" > .switchyard/trust-asked
  IFS= read -r -n1 key
  echo "$key" >> .switchyard/trust-keys.log
  if [[ "$key" != "2" ]]; then exit 1; fi
  touch .switchyard/trusted
fi
echo "agent ready${resumed:+ (resumed $conv)}"
while IFS= read -r line; do
  echo "$line" >> .switchyard/stdin.log
  if [[ "$line" == "prompt "* || "$line" == "prompt-slow "* ]]; then
    # A second PreToolUse hook of the owner can delay the dialog: "prompt-slow" waits 1 s.
    [[ "$line" == "prompt-slow "* ]] && sleep 1
    cmd="${line#prompt }"; cmd="${cmd#prompt-slow }"
    printf '\n%s\n Bash command\n\n   %s\n%s\n\n Do you want to proceed?\n ❯ 1. Yes\n   2. No\n\n tab to amend · esc to cancel\n' "$(rule ─)" "$cmd" "$(rule ╌)"
    border
    # Typing while asked queues the text (and fires UserPromptSubmit); only 1 or 2 answers.
    stty -echo 2>/dev/null
    while IFS= read -r -n1 key; do
      if [[ "$key" == "1" || "$key" == "2" ]]; then break; fi
      echo "$key" >> .switchyard/typed.log
    done
    stty echo 2>/dev/null
    echo "$key" >> .switchyard/keys.log
    echo "key: $key"
  fi
  if [[ "$line" == exit ]]; then exit 0; fi
  if [[ "$line" == crash ]]; then exit 3; fi
done
