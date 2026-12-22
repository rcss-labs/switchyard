#!/usr/bin/env bash
# Fake agent for tests: records its environment, arguments and input, and shows a Claude-style
# permission dialog when told "prompt <command>".
mkdir -p .switchyard
env | sort > .switchyard/env.log
printf '%s\n' "$@" > .switchyard/argv.log
# Real agents take a while to start; a test asks for that in its first prompt.
[[ "$*" == *"slow start"* ]] && sleep 0.7
# Like Claude, leave a transcript once there is a conversation; tests keep it under the scratch
# root's home so nothing touches the real home directory.
conv=""; resumed=""
args=("$@")
for ((i = 0; i < ${#args[@]}; i++)); do
  [[ "${args[i]}" == "--session-id" ]] && conv="${args[i+1]}"
  [[ "${args[i]}" == "--resume" ]] && { conv="${args[i+1]}"; resumed=1; }
  [[ "${args[i]}" == "resume" ]] && { conv="${args[i+1]}"; resumed=1; }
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
# sed, not tr: GNU tr works on bytes and would tear a line-drawing character apart.
rule() { printf '%*s\n' 120 '' | sed "s/ /$1/g"; }
border() { printf '%s %s ─\n' "$(printf '%*s' 100 '' | sed 's/ /─/g')" "$name"; }
# Claude's trust dialog: no numbers, "No, exit" preselected, arrows move, Enter confirms.
trust_dialog() {
  local on=no key rest
  while true; do
    printf '\033[H\033[2J Trust this folder?\n\n %s\n\n Files here can run code without asking. Learn more: https://code.claude.com/docs/en/permissions\n\n' "$PWD"
    if [[ $on == no ]]; then printf ' ❯ No, exit\n   Yes, I trust this folder\n'; else printf '   No, exit\n ❯ Yes, I trust this folder\n'; fi
    printf '\n enter to confirm · esc to cancel\n'
    IFS= read -rs -n1 key
    if [[ $key == $'\033' ]]; then
      IFS= read -rs -n2 rest
      if [[ $on == no ]]; then on=yes; else on=no; fi
    elif [[ -z $key ]]; then
      TRUST_ANSWER=$on
      return
    fi
  done
}
is_claude=""; for a in "${args[@]}"; do [[ "$a" == "--settings" ]] && is_claude=1; done
if [[ -n "$is_claude" && ! -f .switchyard/trusted ]]; then
  echo "$PWD" > .switchyard/trust-asked
  trust_dialog
  echo "$TRUST_ANSWER" >> .switchyard/trust-keys.log
  if [[ "$TRUST_ANSWER" != yes ]]; then exit 1; fi
  touch .switchyard/trusted
fi
# Codex: the trust dialog is skipped only when the generated profile trusts this very folder
# (Codex saves its own answer into that file, so Core writes the entry on every launch).
if [[ -z "$is_claude" ]]; then
  profile=""
  for ((i = 0; i < ${#args[@]}; i++)); do [[ "${args[i]}" == "-p" ]] && profile="${args[i+1]}"; done
  trusted=""
  if [[ -n "$profile" && -f "${CODEX_HOME:-/nonexistent}/$profile.config.toml" ]]; then
    for p in "$PWD" "$(pwd -P)"; do
      grep -qF "[projects.\"$p\"]" "$CODEX_HOME/$profile.config.toml" && trusted=1
    done
  fi
  if [[ -z "$trusted" ]]; then
    printf ' Do you trust the contents of this directory? Working with untrusted contents comes with higher risk of prompt injection.\n\n %s\n\n ❯ 1. Trust and continue\n   2. Quit\n\n Press enter to continue\n' "$PWD"
    echo shown >> .switchyard/codex-trust-shown
    IFS= read -r -n1 key
    echo "$key" >> .switchyard/trust-keys.log
    if [[ "$key" != "1" ]]; then exit 0; fi
  fi
fi
echo "agent ready${resumed:+ (resumed $conv)}"
[[ -n "$is_claude" ]] && printf '❯ \0337\033[2mrun the curl again\033[0m\0338\n'
# Codex treats text that arrives together with Enter as a paste: that Enter is a newline in the
# input box, not a submit. The input line is drawn as "› <text>" like the real one.
read_codex_line() {
  python3 -c '
import os, sys, termios, time, tty
fd = 0
old = termios.tcgetattr(fd)
tty.setcbreak(fd)
buf, last = "", None
# the empty box shows a dim placeholder, as the real Codex does
sys.stdout.write("› \x1b7\x1b[2mAsk anything\x1b[0m\x1b8"); sys.stdout.flush()
try:
    while True:
        data = os.read(fd, 1)
        if not data:
            sys.exit(1)
        ch, now = data.decode("utf-8", "replace"), time.time()
        if ch in "\r\n":
            if last is not None and now - last < 0.4:
                buf += " "          # a pasted newline: the text stays in the input box
            else:
                sys.stdout.write("\n"); sys.stdout.flush()
                break
        else:
            buf += ch
            sys.stdout.write(ch); sys.stdout.flush()
        last = now
finally:
    termios.tcsetattr(fd, termios.TCSADRAIN, old)
open(".switchyard/line.tmp", "w").write(buf)
' || return 1
  line="$(cat .switchyard/line.tmp)"
}
next_line() {
  if [[ -n "$is_claude" ]]; then
    # a test can ask for a live input box, so text typed and not sent shows after the cursor
    [[ -f .switchyard/draw-prompt ]] && printf '\n❯ \0337\033[2mrun the curl again\033[0m\0338'
    IFS= read -r line; else read_codex_line; fi
}
while next_line; do
  echo "$line" >> .switchyard/stdin.log
  if [[ "$line" == "prompt "* || "$line" == "prompt-slow "* ]]; then
    # A second PreToolUse hook of the owner can delay the dialog: "prompt-slow" waits 1 s.
    [[ "$line" == "prompt-slow "* ]] && sleep 1
    cmd="${line#prompt }"; cmd="${cmd#prompt-slow }"
    # Before the dialog is drawn: a key typed at once must not be echoed below it.
    stty -echo 2>/dev/null
    printf '\n%s\n Bash command\n Run it\n\n%s\n %s\n%s\n\n Do you want to proceed?\n ❯ 1. Yes\n   2. No\n\n tab to amend · esc to cancel\n' "$(rule ─)" "$(rule ╌)" "$cmd" "$(rule ╌)"
    border
    # Typing while asked queues the text (and fires UserPromptSubmit); only 1 or 2 answers.
    while IFS= read -r -n1 key; do
      if [[ "$key" == "1" || "$key" == "2" ]]; then break; fi
      echo "$key" >> .switchyard/typed.log
    done
    stty echo 2>/dev/null
    echo "$key" >> .switchyard/keys.log
    echo "key: $key"
  fi
  if [[ "$line" == show-trust ]]; then
    trust_dialog; echo "$TRUST_ANSWER" >> .switchyard/trust-keys.log
  fi
  if [[ "$line" == exit ]]; then exit 0; fi
  if [[ "$line" == crash ]]; then exit 3; fi
done
