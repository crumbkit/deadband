#!/bin/sh
# Turns the results of CI's `lane` and `macos` jobs into deadband's results
# file, a trew/results/v1 document on standard output. CI's `results` job
# runs it with each job's result, as GitHub Actions reports it in `needs`:
#
#   sh scripts/compliance-results.sh lane=success macos=success
#
# The `lane` job's clippy, tests and skill check judge the rules of
# crumbkit's standard in `lane_rules`, so each takes that job's result.
# KIT-1 and KIT-3 have no lane check in full, so a review in standards.toml
# judges them. The `lane` job's clippy and tests also judge the rules of the
# Rust standards in `rust_lane_rules`, which rust-standards.toml binds to
# them. trew judges BASE-58 from its pin. Each job is also the case `gates/<job>` of standards.toml's
# suite `gates`, printed after the rules.
# `success` is `pass`, `failure` is `fail`, and `cancelled` and `skipped`
# are `not_run` with the code `deadband::lanes::<result>`.
# The script refuses an unknown lane, an unknown result, and a lane that is
# missing or given twice: it exits with 2, says why on standard error and
# prints nothing on standard output. Every string it prints is fixed, so it
# needs no JSON escaping.
set -eu

# The jobs that are the cases of the suite `gates`, in the order printed.
# The ruleset of main requires each of them.
lanes="lane macos"

# The rules of crumbkit's standard that the `lane` job checks, in the order
# printed.
lane_rules="KIT-2 KIT-4 KIT-5 KIT-6 KIT-7 KIT-8 KIT-9 KIT-USE-1 KIT-USE-2 KIT-DUR-1 KIT-DUR-2 KIT-PROC-1 KIT-SKILL-1"

# The rules of the Rust standards that the `lane` job checks, in the order
# printed, after the rules of crumbkit's standard.
rust_lane_rules="BASE-5 BASE-21 BASE-50 DUR-4"

refuse() {
  echo "compliance-results: $1" >&2
  exit 2
}

# A result inherited from the environment would stand in for a missing
# argument, so only the arguments set them.
unset result_lane result_macos

for argument in "$@"; do
  lane="${argument%%=*}"
  result="${argument#*=}"
  case "$lane" in
    lane) given="${result_lane+set}" ;;
    macos) given="${result_macos+set}" ;;
    *) refuse "the lane '$lane' judges nothing; the lanes are: $lanes" ;;
  esac
  if [ -n "$given" ]; then
    refuse "the lane '$lane' is given twice"
  fi
  case "$result" in
    success | failure | cancelled | skipped) ;;
    *) refuse "the lane '$lane' has the result '$result'; a result is success, failure, cancelled or skipped" ;;
  esac
  case "$lane" in
    lane) result_lane="$result" ;;
    macos) result_macos="$result" ;;
  esac
done

if [ -z "${result_lane+set}" ]; then
  refuse "the lane 'lane' has no result; give lane=<result>"
fi
if [ -z "${result_macos+set}" ]; then
  refuse "the lane 'macos' has no result; give macos=<result>"
fi

entries=""

# Appends the entry of the rule or case $1 that the job $2 judged with $3.
add() {
  case "$3" in
    success) entry="{\"id\": \"$1\", \"result\": \"pass\"}" ;;
    failure) entry="{\"id\": \"$1\", \"result\": \"fail\", \"output\": \"the $2 job failed; its log in this workflow run says why\"}" ;;
    *) entry="{\"id\": \"$1\", \"result\": \"not_run\", \"code\": \"deadband::lanes::$3\", \"message\": \"The $2 job was $3, so this run did not judge it.\"}" ;;
  esac
  entries="$entries${entries:+,
}    $entry"
}

for rule in $lane_rules; do
  add "crumbkit/$rule" lane "$result_lane"
done
for rule in $rust_lane_rules; do
  add "rust-standards/$rule" lane "$result_lane"
done
add gates/lane lane "$result_lane"
add gates/macos macos "$result_macos"

printf '{\n  "schema": "trew/results/v1",\n  "rules": [\n%s\n  ]\n}\n' "$entries"
