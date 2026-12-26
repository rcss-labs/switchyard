#!/usr/bin/env bash
# One run on the Mac that answers the questions of the launcher's trial (Task S).
# Written for the bash 3.2 of macOS.
set -euo pipefail

usage() {
    cat <<'USAGE'
Usage: ./run.sh [--dry-run] [--no-look] [--no-intents] [--help]

Builds a throwaway app (com.rcsslabs.switchyard.trial), puts it into
/Applications/SwitchyardTrial.app, asks macOS the questions of the trial, then
clears its search index and removes the app. No sudo. It writes only into this
folder, that app and that app's index. The installed Switchyard is not touched.

  --dry-run     print what would be run, change nothing
  --no-look     nobody sits at the Mac: no stops, what needs eyes says "not seen"
  --no-intents  skip App Intents (about 15 minutes instead of 30 at most)

Put the folder directly into your home folder or /tmp, not into Desktop,
Documents or Downloads (the app may not write there without a permission).
With the two stops: close windows with private content first, because the screen
is captured while you search. Look at the pictures before you copy them back.

Copy back: the folder results-<time> (or its .zip). results.txt has the answers.
Exit codes: 0 run finished, 2 usage, 3 cannot start here.
USAGE
}

DRY=0
LOOK=1
INTENTS=1
while [ $# -gt 0 ]; do
    case "$1" in
        --dry-run) DRY=1 ;;
        --no-look) LOOK=0 ;;
        --no-intents) INTENTS=0 ;;
        --help | -h) usage; exit 0 ;;
        *) usage >&2; exit 2 ;;
    esac
    shift
done

HERE="$(cd "$(dirname "$0")" && pwd -P)"
readonly HERE
readonly APP=/Applications/SwitchyardTrial.app
readonly BUNDLE_ID=com.rcsslabs.switchyard.trial
readonly EXE="$APP/Contents/MacOS/SwitchyardTrial"
readonly LSREGISTER=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
readonly KEYS="app_builds_and_signs
url_reaches_running_app
url_starts_closed_app
index_write_without_error
index_query_finds_items
index_delete_all_removes_items
spotlight_shows_plain_items
return_hands_item_id_to_closed_app
return_hands_item_id_to_running_app
spotlight_drops_items_after_delete_all
spotlight_drops_items_after_app_deleted
intents_code_compiles
intents_metadata_made_without_xcode_build
intents_metadata_in_signed_bundle
intents_index_entities_without_error
intents_query_finds_entities
intents_system_knows_app
spotlight_shows_entity
spotlight_runs_open_intent
spotlight_runs_text_intent
entitlement_or_developer_id_asked
screen_may_be_captured"

STAMP="$(date +%Y%m%d-%H%M%S)"
RESULTS="$HERE/results-$STAMP"
# Spotlight and LaunchServices leave folders named .noindex alone: the copies built here stay unknown.
WORK="$HERE/work.noindex"
KEEP="$WORK/keep"

say() { printf '\n== %s\n' "$*"; }
note() {
    printf '%s\n' "$*"
    if [ "$DRY" = 0 ]; then printf '%s\n' "$*" >>"$RESULTS/run.log"; fi
}

# answer KEY yes|no|"not seen" [detail]
answer() {
    local detail
    if [ "$DRY" = 1 ]; then note "would answer $1"; return 0; fi
    detail="$(printf '%s' "${3:-}" | tr '\n\t' '  ' | cut -c1-600)"
    note "ANSWER $1: $2 ${detail}"
    if [ "$DRY" = 0 ]; then printf '%s\t%s\n' "$2" "$detail" >"$RESULTS/answers/$1"; fi
}

# limited SECONDS command...: macOS has no `timeout`. Output goes to the caller's stdout.
limited() {
    local seconds=$1 pid watchdog status=0
    shift
    if [ "$DRY" = 1 ]; then
        printf 'DRY (limit %ss):' "$seconds" >&2
        printf ' %q' "$@" >&2
        printf '\n' >&2
        return 0
    fi
    "$@" &
    pid=$!
    (
        sleep "$seconds" || exit 0 # killed: the command finished in time
        echo "time limit of ${seconds}s reached: $1" >>"$RESULTS/run.log"
        pkill -TERM -P "$pid" || true
        kill -TERM "$pid" || true
        pause 3
        kill -KILL "$pid" || true
    ) >/dev/null 2>&1 &
    watchdog=$!
    wait "$pid" || status=$?
    pkill -P "$watchdog" >/dev/null 2>&1 || true
    kill "$watchdog" >/dev/null 2>&1 || true
    wait "$watchdog" 2>/dev/null || true
    return "$status"
}

# logged FILE SECONDS command...: the exact command, its output and exit code go to FILE.
logged() {
    local file=$1 seconds=$2 status=0
    shift 2
    if [ "$DRY" = 1 ]; then limited "$seconds" "$@"; return 0; fi
    { printf '$'; printf ' %q' "$@"; printf '\n'; } >>"$RESULTS/$file"
    limited "$seconds" "$@" >>"$RESULTS/$file" 2>&1 || status=$?
    printf '[exit %s]\n\n' "$status" >>"$RESULTS/$file"
    return "$status"
}

pause() { if [ "$DRY" = 0 ]; then sleep "$1"; fi; }

is_own_app() {
    [ -f "$1/Contents/Info.plist" ] &&
        [ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$1/Contents/Info.plist" 2>/dev/null)" = "$BUNDLE_ID" ] &&
        /usr/libexec/PlistBuddy -c 'Print :SwitchyardTrialLogDir' "$1/Contents/Info.plist" >/dev/null 2>&1
}

quit_app() {
    if [ "$DRY" = 1 ]; then echo "DRY: pkill -f ^$EXE" >&2; return 0; fi
    pkill -f "^$EXE" >/dev/null 2>&1 || return 0
    sleep 2
    pkill -KILL -f "^$EXE" >/dev/null 2>&1 || true
}

# app_command NAME: runs one command in a new instance of the installed app and
# prints its answer. Fails unless the first line is "ok".
app_command() {
    local file="$RESULTS/app-$1.txt"
    if [ "$DRY" = 1 ]; then limited 60 /usr/bin/open -n -W "$APP" --args "$1"; return 0; fi
    rm -f "$file"
    logged open.log 60 /usr/bin/open -n -W "$APP" --args "$1" || true
    if [ ! -f "$file" ]; then echo "error: the app wrote no answer (see app.log, open.log)"; return 1; fi
    cat "$file"
    [ "$(head -n 1 "$file")" = ok ]
}

# install_app SOURCE_BUNDLE
install_app() {
    quit_app
    if [ "$DRY" = 0 ] && [ -e "$APP" ] && ! is_own_app "$APP"; then
        note "$APP is not the trial's own; not touched"
        return 1
    fi
    if [ "$DRY" = 0 ]; then rm -rf "$APP"; fi
    APP_TOUCHED=1
    logged install.log 60 /usr/bin/ditto "$1" "$APP" || return 1
    logged install.log 60 "$LSREGISTER" -f "$APP" || true
    pause 3
}

remove_app() {
    quit_app
    if [ "$DRY" = 1 ]; then echo "DRY: lsregister -u $APP; rm -rf $APP" >&2; return 0; fi
    # What this run put there is removed even when half copied.
    [ "$APP_TOUCHED" = 1 ] || is_own_app "$APP" || return 0
    "$LSREGISTER" -u "$APP" >/dev/null 2>&1 || true
    rm -rf "$APP"
}

# The build of one variant. BIN is set to the binary.
# swift_build VARIANT LOG [swift build arguments...]
BIN=""
swift_build() {
    local variant=$1 log=$2 dir
    shift 2
    local common
    common=(--package-path "$HERE/package" --scratch-path "$WORK/build-$variant"
        --cache-path "$WORK/cache" --config-path "$WORK/config" --security-path "$WORK/security")
    logged "$log" 420 swift build "${common[@]}" "$@" --product SwitchyardTrial || return 1
    if [ "$DRY" = 1 ]; then BIN="$WORK/build-$variant/SwitchyardTrial"; return 0; fi
    dir="$(swift build "${common[@]}" "$@" --show-bin-path 2>>"$RESULTS/$log")" || return 1
    BIN="$dir/SwitchyardTrial"
    [ -x "$BIN" ]
}

# assemble BINARY NAME [METADATA_DIR]: an ad hoc signed bundle in $KEEP/NAME.
assemble() {
    local bundle="$KEEP/$2/SwitchyardTrial.app"
    if [ "$DRY" = 0 ]; then
        rm -rf "${KEEP:?}/$2"
        mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
        cp "$1" "$bundle/Contents/MacOS/SwitchyardTrial"
        sed -e "s|@LOG_DIR@|$RESULTS|" -e "s|@BUILD_NUMBER@|$(date +%s)|" \
            "$HERE/package/Info.plist.in" >"$bundle/Contents/Info.plist"
        if [ -n "${3:-}" ]; then cp -R "$3" "$bundle/Contents/Resources/Metadata.appintents"; fi
    fi
    logged sign.log 30 plutil -lint "$bundle/Contents/Info.plist" || return 1
    logged sign.log 60 codesign --force --deep --sign - "$bundle" || return 1
    logged sign.log 60 codesign --verify --deep --strict "$bundle" || return 1
    logged sign.log 30 codesign -dvv --entitlements - "$bundle" || true
}

step_environment() {
    logged env.txt 30 sw_vers || true
    logged env.txt 30 uname -m || true
    logged env.txt 30 xcode-select -p || true
    logged env.txt 60 xcodebuild -version || true
    logged env.txt 60 swift --version || true
    logged env.txt 60 xcrun --sdk macosx --show-sdk-version || true
    logged env.txt 30 mdutil -s / || true
}

step_plain_app() {
    say "Building the plain app"
    if swift_build plain build-plain.log -c release && assemble "$BIN" plain && install_app "$KEEP/plain/SwitchyardTrial.app"; then
        answer app_builds_and_signs yes "swift build -c release, codesign --sign -"
        return 0
    fi
    answer app_builds_and_signs no "see build-plain.log, sign.log, install.log"
    return 1
}

seen_in_log() { [ "$DRY" = 0 ] && grep -F -q -- "$1" "$RESULTS/app.log" 2>/dev/null; }

step_url() {
    say "1. The address scheme"
    logged open.log 30 /usr/bin/open "$APP" || true
    pause 4
    logged open.log 30 /usr/bin/open "switchyard-trial://agent/x" || true
    pause 5
    if seen_in_log "URL switchyard-trial://agent/x"; then
        answer url_reaches_running_app yes "app.log"
    else
        answer url_reaches_running_app no "nothing in app.log, see open.log"
    fi
    quit_app
    logged open.log 30 /usr/bin/open "switchyard-trial://agent/y" || true
    pause 6
    if seen_in_log "URL switchyard-trial://agent/y"; then
        answer url_starts_closed_app yes "app.log"
    else
        answer url_starts_closed_app no "nothing in app.log, see open.log"
    fi
    quit_app
}

step_index() {
    say "2. A Spotlight index of its own"
    local out
    INDEX_DIRTY=1
    if out="$(app_command write)"; then
        answer index_write_without_error yes
    else
        answer index_write_without_error no "$out"
    fi
    pause 15
    out="$(app_command query)" || true
    if printf '%s' "$out" | grep -q 'count=3'; then
        answer index_query_finds_items yes "$out"
    else
        answer index_query_finds_items no "$out"
    fi
    logged mdfind.log 30 mdfind zyxtrial || true
    if out="$(app_command delete)"; then
        pause 10
        out="$(app_command query)" || true
        if printf '%s' "$out" | grep -q 'count=0'; then
            # "Gone" means nothing if the items were never found.
            if grep -q '^yes' "$RESULTS/answers/index_query_finds_items" 2>/dev/null; then
                answer index_delete_all_removes_items yes
            else
                answer index_delete_all_removes_items "not seen" "the query never found them"
            fi
        else
            answer index_delete_all_removes_items no "$out"
        fi
    else
        answer index_delete_all_removes_items no "$out"
    fi
    # Again, for the looks at Spotlight.
    app_command write >/dev/null || true
}

# The protocols whose constant values the compiler has to write down.
write_protocols() {
    printf '%s' '["AppIntent","OpenIntent","EntityQuery","AppEntity","IndexedEntity","TransientEntity","AppEnum","AppShortcutProviding","AppShortcutsProvider","AnyResolverProviding","AppIntentsPackage","DynamicOptionsProvider","_IntentValueRepresentable","_AssistantIntentsProvider","_GenerativeFunctionExtractable"]' >"$1"
}

has_metadata() {
    [ -f "$1/Metadata.appintents/extract.actionsdata" ] &&
        grep -q 'OpenTrialAgentIntent' "$1/Metadata.appintents/extract.actionsdata"
}

# try_processor VARIANT: the likely ways one after the other. Sets METADATA.
METADATA=""
try_processor() {
    local variant=$1 way out file work
    work="$WORK/build-$variant"
    local processor sdk toolchain xcode_build triple
    if [ "$DRY" = 1 ]; then
        processor=appintentsmetadataprocessor sdk=SDK toolchain=TOOLCHAIN xcode_build=BUILD
    else
        processor="$(xcrun --find appintentsmetadataprocessor 2>>"$RESULTS/metadata.log")" || {
            note "no appintentsmetadataprocessor in this toolchain"
            return 1
        }
        sdk="$(xcrun --sdk macosx --show-sdk-path)" || return 1
        toolchain="$(cd "$(dirname "$processor")/../.." && pwd)"
        xcode_build="$(xcodebuild -version 2>/dev/null | awk '/^Build version/ {print $3}')" || true
    fi
    triple="$(uname -m)-apple-macos15.0"
    local consts=() deps=()
    if [ "$DRY" = 0 ]; then
        find "$work" -name '*.swiftconstvalues' -type f >"$RESULTS/constvalues-$variant.txt" 2>/dev/null || true
        find "$HERE/package/Sources/SwitchyardTrial" -name '*.swift' -type f >"$RESULTS/sources.txt"
        if [ ! -s "$RESULTS/constvalues-$variant.txt" ]; then
            note "build '$variant' wrote no .swiftconstvalues"
            return 1
        fi
        while IFS= read -r file; do consts+=(--swift-const-vals "$file"); done <"$RESULTS/constvalues-$variant.txt"
        file="$(find "$work" \( -name 'link.dat' -o -name '*dependency_info.dat' \) -path '*SwitchyardTrial*' -type f | head -n 1)"
        if [ -z "$file" ] && [ -f "$work/link.dat" ]; then file="$work/link.dat"; fi
        if [ -n "$file" ]; then deps=(--dependency-file "$file"); fi
    fi

    local base sources_args=()
    base=(--toolchain-dir "$toolchain" --module-name SwitchyardTrial --sdk-root "$sdk"
        --target-triple "$triple" --binary-file "$BIN")
    if [ "$DRY" = 0 ]; then
        while IFS= read -r file; do sources_args+=(--source-files "$file"); done <"$RESULTS/sources.txt"
    fi
    local lists full
    lists=(--source-file-list "$RESULTS/sources.txt" --swift-const-vals-list "$RESULTS/constvalues-$variant.txt")
    full=(--platform-family macOS --deployment-target 15.0 --bundle-identifier "$BUNDLE_ID"
        --compile-time-extraction --deployment-aware-processing --no-app-shortcuts-localization)
    if [ -n "$xcode_build" ]; then full+=(--xcode-version "$xcode_build"); fi

    for way in lists lists-deps repeated minimal; do
        out="$WORK/metadata-$variant-$way"
        if [ "$DRY" = 0 ]; then rm -rf "$out"; mkdir -p "$out"; fi
        local args
        case "$way" in
            lists) args=("${base[@]}" "${lists[@]}" "${full[@]}") ;;
            lists-deps) args=("${base[@]}" "${lists[@]}" "${full[@]}" ${deps[@]+"${deps[@]}"} --force) ;;
            repeated) args=("${base[@]}" ${sources_args[@]+"${sources_args[@]}"} ${consts[@]+"${consts[@]}"}
                --deployment-target 15.0 --compile-time-extraction) ;;
            minimal) args=("${base[@]}" "${lists[@]}") ;;
        esac
        logged metadata.log 90 "$processor" "${args[@]}" --output "$out" || true
        if [ "$DRY" = 1 ] || has_metadata "$out"; then
            METADATA="$out/Metadata.appintents"
            note "metadata made: build '$variant', way '$way'"
            if [ "$DRY" = 0 ]; then printf 'build=%s way=%s\n' "$variant" "$way" >"$RESULTS/metadata-recipe.txt"; fi
            return 0
        fi
        # Kept as evidence when the file is there but does not name the intent.
        if [ -d "$out/Metadata.appintents" ]; then cp -R "$out/Metadata.appintents" "$RESULTS/metadata-$variant-$way"; fi
    done
    return 1
}

step_intents() {
    say "3. App Intents"
    local protocols="$WORK/protocols.json" toolchain_lists variant deadline compiled="" best=""
    if [ "$DRY" = 0 ]; then
        write_protocols "$protocols"
        cp "$protocols" "$RESULTS/protocols.json"
        toolchain_lists="$(dirname "$(dirname "$(xcrun --find swiftc 2>/dev/null)")")/share/swift/SwiftConstantValues"
        if [ -d "$toolchain_lists" ]; then cp -R "$toolchain_lists" "$RESULTS/toolchain-SwiftConstantValues" || true; fi
    fi
    logged metadata.log 30 xcrun appintentsmetadataprocessor --help || true
    logged metadata.log 30 swift build --help || true

    local base emit gather
    base=(-Xswiftc -DTRIAL_INTENTS)
    emit=(-Xswiftc -emit-const-values)
    gather=(-Xswiftc -Xfrontend -Xswiftc -const-gather-protocols-file -Xswiftc -Xfrontend -Xswiftc "$protocols")
    deadline=$((SECONDS + 900))

    # Which build writes the constant values depends on the toolchain.
    for variant in swiftbuild swiftbuild-gather native native-debug native-path; do
        if [ "$SECONDS" -ge "$deadline" ]; then note "15 minutes for App Intents are used up"; break; fi
        local args link
        link=(-Xlinker -dependency_info -Xlinker "$WORK/build-$variant/link.dat")
        case "$variant" in
            swiftbuild) args=(-c release --build-system swiftbuild "${base[@]}" "${emit[@]}") ;;
            swiftbuild-gather) args=(-c release --build-system swiftbuild "${base[@]}" "${emit[@]}" "${gather[@]}") ;;
            native) args=(-c release --build-system native "${base[@]}" "${emit[@]}" "${gather[@]}" "${link[@]}") ;;
            native-debug) args=(-c debug --build-system native "${base[@]}" "${emit[@]}" "${gather[@]}" "${link[@]}") ;;
            native-path) args=(-c release "${base[@]}" "${gather[@]}" "${link[@]}"
                -Xswiftc -Xfrontend -Xswiftc -emit-const-values-path
                -Xswiftc -Xfrontend -Xswiftc "$WORK/build-$variant/SwitchyardTrial.swiftconstvalues") ;;
        esac
        if [ "$DRY" = 0 ]; then mkdir -p "$WORK/build-$variant"; fi
        swift_build "$variant" "build-$variant.log" "${args[@]}" || continue
        compiled="$variant"
        best="$BIN"
        if try_processor "$variant"; then break; fi
    done
    # A SwiftPM without --build-system: the plain call, which also tells whether the code compiles.
    if [ -z "$compiled" ] && swift_build intents-only build-intents-only.log -c release "${base[@]}"; then
        compiled=intents-only
        best="$BIN"
    fi

    if [ -z "$compiled" ]; then
        answer intents_code_compiles no "see build-*.log"
        answer intents_metadata_made_without_xcode_build "not seen" "the code did not compile"
        return 1
    fi
    answer intents_code_compiles yes "$compiled"
    if [ -n "$METADATA" ]; then
        answer intents_metadata_made_without_xcode_build yes "metadata-recipe.txt, metadata.log"
        if [ "$DRY" = 0 ]; then cp -R "$METADATA" "$RESULTS/Metadata.appintents"; fi
    else
        answer intents_metadata_made_without_xcode_build no "see metadata.log and build-*.log"
    fi

    # Without metadata the app is still tried: what indexAppEntities says is evidence too.
    if ! assemble "$best" intents "$METADATA" || ! install_app "$KEEP/intents/SwitchyardTrial.app"; then
        answer intents_metadata_in_signed_bundle no "sign or install failed, see sign.log"
        install_app "$KEEP/plain/SwitchyardTrial.app" || true
        return 1
    fi
    if [ "$DRY" = 1 ] || has_metadata "$APP/Contents/Resources"; then
        answer intents_metadata_in_signed_bundle yes "$APP/Contents/Resources/Metadata.appintents"
    else
        answer intents_metadata_in_signed_bundle no
    fi
    INTENTS_APP=1
    logged open.log 30 /usr/bin/open "$APP" || true
    pause 8
    quit_app
    local out
    if out="$(app_command entities)"; then
        answer intents_index_entities_without_error yes
    else
        answer intents_index_entities_without_error no "$out"
    fi
    pause 15
    out="$(app_command query-entities)" || true
    if printf '%s' "$out" | grep -q 'count=[1-9]'; then
        answer intents_query_finds_entities yes "$out"
    else
        answer intents_query_finds_entities no "$out"
    fi
}

step_system_knows() {
    logged system-log.txt 90 /usr/bin/log show --last 20m --info --style compact \
        --predicate "eventMessage CONTAINS \"$BUNDLE_ID\" OR eventMessage CONTAINS \"TrialAgent\"" || true
    [ "$INTENTS_APP" = 1 ] || return 0
    # Only a line of the App Intents daemon counts; silence proves nothing.
    if [ "$DRY" = 0 ] && grep -E 'linkd|appintentsd' "$RESULTS/system-log.txt" | grep -q "$BUNDLE_ID"; then
        answer intents_system_knows_app yes "linkd lines in system-log.txt: read them"
    else
        answer intents_system_knows_app "not seen" "no line of the App Intents daemon; see system-log.txt"
    fi
}

capture() {
    [ "$MAY_CAPTURE" = 1 ] || return 0
    logged capture.log 20 /usr/sbin/screencapture -x "$RESULTS/$1.png" || true
}

step_capture_permission() {
    if [ "$DRY" = 1 ]; then echo "DRY: swift -e CGPreflightScreenCaptureAccess()" >&2; return 0; fi
    local out
    printf 'import CoreGraphics\nprint(CGPreflightScreenCaptureAccess())\n' >"$WORK/preflight.swift"
    out="$(limited 90 swift -module-cache-path "$WORK/module-cache" "$WORK/preflight.swift" 2>>"$RESULTS/capture.log")" || true
    if [ "$out" = true ]; then
        MAY_CAPTURE=1
        answer screen_may_be_captured yes
    else
        answer screen_may_be_captured no "this terminal has no Screen Recording permission; no pictures"
    fi
}

# Sets the caller's `reply`.
read_reply() {
    reply=""
    if [ "$DRY" = 0 ]; then read -r -t 600 reply || true; fi
}

wait_enter() {
    if [ "$DRY" = 1 ]; then echo "DRY stop: $1" >&2; return 0; fi
    printf '%s\n[Enter] ' "$1"
    read -r -t 600 _ || true
}

# ask KEY question
ask() {
    local reply=""
    if [ "$DRY" = 1 ]; then echo "DRY ask: $2" >&2; return 0; fi
    printf '%s [y/n, anything else = not seen] ' "$2"
    read_reply
    case "$reply" in
        y | Y) answer "$1" yes "the look" ;;
        n | N) answer "$1" no "the look" ;;
        *) answer "$1" "not seen" ;;
    esac
}

log_lines() {
    if [ -f "$RESULTS/app.log" ]; then wc -l <"$RESULTS/app.log" | tr -d ' '; else echo 0; fi
}
# new_in_log BEFORE PATTERN
new_in_log() { tail -n "+$(($1 + 1))" "$RESULTS/app.log" 2>/dev/null | grep -E -q -- "$2"; }

step_look_first() {
    say "STOP 1 of 2: a look at Spotlight (about 4 minutes)"
    quit_app
    pause 20
    wait_enter "After Enter you have 20 seconds: open Spotlight (Cmd-Space), type  zyxtrial  and leave it open."
    pause 20
    capture spotlight-zyxtrial
    ask spotlight_shows_plain_items "Did Spotlight list zyxtrial-login-fix (or its two brothers)?"

    local before
    quit_app
    before="$(log_lines)"
    wait_enter "Spotlight, type  zyxtrial , select zyxtrial-login-fix, press Return. Come back here. (Not listed: just Enter.)"
    pause 3
    if new_in_log "$before" 'CONTINUE .*id=id-zyxtrial'; then
        answer return_hands_item_id_to_closed_app yes "app.log"
    elif grep -q '^yes' "$RESULTS/answers/spotlight_shows_plain_items" 2>/dev/null; then
        answer return_hands_item_id_to_closed_app no "nothing in app.log"
    fi
    logged open.log 30 /usr/bin/open "$APP" || true
    pause 3
    before="$(log_lines)"
    wait_enter "The app is running now. Once more: Spotlight,  zyxtrial , choose zyxtrial-mongo-move, Return. Come back."
    pause 3
    if new_in_log "$before" 'CONTINUE .*id=id-zyxtrial'; then
        answer return_hands_item_id_to_running_app yes "app.log"
    elif grep -q '^yes' "$RESULTS/answers/spotlight_shows_plain_items" 2>/dev/null; then
        answer return_hands_item_id_to_running_app no "nothing in app.log"
    fi

    if [ "$INTENTS_APP" = 1 ]; then
        before="$(log_lines)"
        wait_enter "After Enter, 20 seconds: Spotlight, type  qvxintent  and leave it open."
        pause 20
        capture spotlight-qvxintent
        ask spotlight_shows_entity "Did Spotlight list qvxintent-login-fix?"
        wait_enter "Spotlight,  qvxintent , choose one, press Return. Come back. (Not listed: just Enter.)"
        pause 3
        if new_in_log "$before" 'INTENT open'; then
            answer spotlight_runs_open_intent yes "app.log"
        elif new_in_log "$before" 'CONTINUE '; then
            answer spotlight_runs_open_intent no "Return reached the app as an activity, not as the intent; app.log"
        elif grep -q '^yes' "$RESULTS/answers/spotlight_shows_entity" 2>/dev/null; then
            answer spotlight_runs_open_intent no "nothing in app.log"
        fi
        before="$(log_lines)"
        wait_enter "Spotlight, type  New Trial Agent , choose it, type a few words if asked, Return. Come back."
        pause 3
        if new_in_log "$before" 'INTENT new'; then
            answer spotlight_runs_text_intent yes "app.log"
        else
            printf 'Nothing reached the app. Did Spotlight list "New Trial Agent"? [y/n] '
            read_reply
            case "$reply" in
                y | Y) answer spotlight_runs_text_intent no "listed, but nothing reached the app" ;;
                n | N) answer spotlight_runs_text_intent no "not listed" ;;
                *) answer spotlight_runs_text_intent "not seen" ;;
            esac
        fi
    fi
    local reply=""
    printf 'Did macOS show a dialog about permission, developer or signature? [y/n] '
    read_reply
    note "dialog seen by the owner: ${reply:-no reply}"
    if [ "$reply" = y ]; then
        printf 'What did it say (one line)? '
        read_reply
        note "dialog text: $reply"
    fi
}

step_look_second() {
    say "STOP 2 of 2: what stays in Spotlight (about 1 minute)"
    local orphan_written=0
    app_command orphan >/dev/null && orphan_written=1
    pause 10
    app_command delete >/dev/null || true
    remove_app
    pause 20
    wait_enter "The app is deleted. After Enter, 20 seconds: Spotlight, type  zyxtrial  and leave it open."
    pause 20
    capture spotlight-after-delete-all
    local reply=""
    printf 'Is every zyxtrial (and qvxintent) result gone? [y/n] '
    read_reply
    # "Gone" means nothing if Spotlight never showed them.
    if grep -q '^yes' "$RESULTS/answers/spotlight_shows_plain_items" 2>/dev/null; then
        case "$reply" in
            y | Y) answer spotlight_drops_items_after_delete_all yes "the look" ;;
            n | N) answer spotlight_drops_items_after_delete_all no "the look" ;;
        esac
        if [ "$orphan_written" = 1 ]; then
            printf 'Now type  wqxorphan  in Spotlight. Is nothing listed? [y/n] '
            reply=""
            read_reply
            case "$reply" in
                y | Y) answer spotlight_drops_items_after_app_deleted yes "not cleared, app deleted, nothing listed" ;;
                n | N) answer spotlight_drops_items_after_app_deleted no "still listed after the app was deleted" ;;
            esac
        fi
    fi
}

step_entitlement() {
    [ "$DRY" = 0 ] || return 0
    local hits
    hits="$(grep -h -i -E 'entitlement|developer id|provisioning|not permitted|errSecMissing|-34018' \
        "$RESULTS"/app.log "$RESULTS"/app-*.txt "$RESULTS"/sign.log "$RESULTS"/metadata.log "$RESULTS"/open.log 2>/dev/null |
        grep -v -E '^\$|--help|^ *-' | head -n 5)" || true
    if [ -n "$hits" ]; then
        answer entitlement_or_developer_id_asked yes "read these: $hits"
    else
        answer entitlement_or_developer_id_asked no "no such message in the logs of signing, the app, the metadata tool; system-log.txt not judged"
    fi
}

APP_TOUCHED=0
INDEX_DIRTY=0
INTENTS_APP=0
MAY_CAPTURE=0
CLEANED=0

cleanup() {
    [ "$CLEANED" = 0 ] || return 0
    CLEANED=1
    set +e
    say "Cleaning up"
    if [ "$DRY" = 1 ]; then
        echo "DRY: reinstall the app if needed, app delete-all, remove the app" >&2
        return 0
    fi
    if [ "$INDEX_DIRTY" = 1 ]; then
        # Only the app itself may clear its index, so it comes back for that.
        if ! is_own_app "$APP"; then
            local kept="$KEEP/plain/SwitchyardTrial.app"
            if [ "$INTENTS_APP" = 1 ]; then kept="$KEEP/intents/SwitchyardTrial.app"; fi
            install_app "$kept"
        fi
        quit_app
        if is_own_app "$APP" && app_command delete-all >/dev/null; then
            note "the trial's index is cleared"
        else
            note "WARNING: the trial's index may not be cleared (app-delete-all.txt)"
        fi
    fi
    if [ "$APP_TOUCHED" = 1 ]; then remove_app; fi
    if [ -e "$APP" ]; then note "WARNING: $APP is still there"; fi
    # The bundles in this folder must not stay known to macOS.
    local bundle
    for bundle in "$KEEP"/*/SwitchyardTrial.app; do
        if [ -d "$bundle" ]; then "$LSREGISTER" -u "$bundle" >/dev/null 2>&1; fi
    done
    rm -rf "$KEEP"
    write_results
}

write_results() {
    local key line
    {
        echo "# Switchyard launcher trial, $STAMP. question <TAB> yes|no|not seen <TAB> detail"
        grep -E -v '^(\$|\[|$)' "$RESULTS/env.txt" 2>/dev/null | sed 's/^/# /'
        for key in $KEYS; do
            line="not seen"
            if [ -f "$RESULTS/answers/$key" ]; then line="$(cat "$RESULTS/answers/$key")"; fi
            printf '%s\t%s\n' "$key" "$line"
        done
    } >"$RESULTS/results.txt"
    cat "$RESULTS/results.txt"
    (cd "$HERE" && zip -q -r "results-$STAMP.zip" "results-$STAMP")
    printf '\nCopy back: %s (or %s.zip)\n' "$RESULTS" "$RESULTS"
}

main() {
    if [ "$DRY" = 0 ]; then
        if [ "$(uname -s)" != Darwin ]; then echo "run.sh: this runs on a Mac (try --dry-run)" >&2; exit 3; fi
        case "$HERE" in
            "$HOME"/Desktop* | "$HOME"/Documents* | "$HOME"/Downloads*)
                echo "run.sh: move this folder out of Desktop, Documents and Downloads" >&2; exit 3 ;;
            *[\&\<\>\|\\]*) echo "run.sh: the folder's path has a character that does not fit: $HERE" >&2; exit 3 ;;
        esac
        if [ -e "$APP" ] && ! is_own_app "$APP"; then
            echo "run.sh: $APP exists and is not the trial's own; not starting" >&2
            exit 3
        fi
        command -v swift >/dev/null || { echo "run.sh: swift is not installed" >&2; exit 3; }
        if [ "$LOOK" = 1 ] && [ ! -t 0 ]; then echo "no terminal: as with --no-look"; LOOK=0; fi
        mkdir -p "$RESULTS/answers" "$WORK" "$KEEP"
        export CLANG_MODULE_CACHE_PATH="$WORK/module-cache" SWIFTPM_MODULECACHE_OVERRIDE="$WORK/module-cache"
    fi
    trap cleanup EXIT
    trap 'exit 130' INT TERM HUP

    step_environment || true
    # Left over from a run that was cut off.
    if [ "$DRY" = 0 ] && is_own_app "$APP"; then quit_app; fi
    if step_plain_app; then
        step_url || true
        step_index || true
        if [ "$INTENTS" = 1 ]; then step_intents || true; fi
        if [ "$LOOK" = 1 ]; then step_capture_permission || true; fi
        step_system_knows || true
        if [ "$LOOK" = 1 ]; then
            step_look_first || true
            step_look_second || true
        else
            say "--no-look: nobody looks at Spotlight, no pictures"
        fi
        step_entitlement || true
    fi
}

main
