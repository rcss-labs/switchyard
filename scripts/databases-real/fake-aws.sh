#!/usr/bin/env bash
# The stand-in `aws` of scripts/databases-real.sh: two questions of `yard`, four profiles. No AWS
# account is reached. The token is what the script put into /tmp/aws-token, and every call is a
# line of /tmp/aws-args.
set -euo pipefail

usage() {
  cat <<U
usage: fake-aws.sh configure get KEY --profile PROFILE
       fake-aws.sh rds generate-db-auth-token --hostname H --port N --username U --region R --profile PROFILE
Profiles: sy-sso, sy-expired (its SSO login is over), sy-role (assumes a role), sy-keys (no SSO).
Exit codes: 0 answered, 1 no such key, 2 usage, 255 the SSO login has expired.
U
}

printf '%s ' "$@" >>/tmp/aws-args
echo >>/tmp/aws-args

words=() profile=""
while (($#)); do
  case $1 in
    -h|--help) usage; exit 0 ;;
    --profile) [[ $# -ge 2 ]] || { usage >&2; exit 2; }; profile=$2; shift 2 ;;
    --hostname|--port|--username|--region|--output) [[ $# -ge 2 ]] || { usage >&2; exit 2; }; shift 2 ;;
    *) words+=("$1"); shift ;;
  esac
done

case "${words[*]:-}" in
  "configure get sso_session"|"configure get sso_start_url")
    [[ $profile != sy-keys && ${words[2]} == sso_session ]] || exit 1
    echo sy ;;
  "configure get role_arn")
    [[ $profile == sy-role ]] || exit 1
    echo arn:aws:iam::111111111111:role/sy-test ;;
  "configure get credential_process") exit 1 ;;
  "rds generate-db-auth-token")
    if [[ $profile == sy-expired ]]; then
      echo "Error when retrieving token from sso: Token has expired and refresh failed" >&2
      exit 255
    fi
    cat /tmp/aws-token ;;
  *) usage >&2; exit 2 ;;
esac
