#!/bin/sh
# Turns the result of CI's `lane` job into deadband's results file, a
# trew/results/v1 document on standard output. CI's `results` job runs it
# with the job's result, as GitHub Actions reports it in `needs`:
#
#   sh scripts/compliance-results.sh lane=success
#
# The `lane` job's clippy, tests and skill check judge the rules of
# crumbkit's standard in `lane_rules`, so each takes the job's result.
# `success` is `pass`, `failure` is `fail`, and `cancelled` and `skipped`
# are `not_run` with the code `deadband::lanes::<result>`. KIT-1 and KIT-3
# have no lane check in full, so a review in standards.toml judges them.
# The script refuses an unknown lane, an unknown result, and a lane that is
# missing or given twice: it exits with 2, says why on standard error and
# prints nothing on standard output. Every string it prints is fixed, so it
# needs no JSON escaping.
set -eu

# The rules of crumbkit's standard that the `lane` job checks, in the order
# printed.
lane_rules="KIT-2 KIT-4 KIT-5 KIT-6 KIT-7 KIT-DUR-1 KIT-DUR-2 KIT-SKILL-1"

refuse() {
  echo "compliance-results: $1" >&2
  exit 2
}

# A result inherited from the environment would stand in for a missing
# argument, so only the arguments set it.
unset result_lane

for argument in "$@"; do
  lane="${argument%%=*}"
  result="${argument#*=}"
  if [ "$lane" != lane ]; then
    refuse "the lane '$lane' judges no rule; the one lane is: lane"
  fi
  if [ -n "${result_lane+set}" ]; then
    refuse "the lane 'lane' is given twice"
  fi
  case "$result" in
    success | failure | cancelled | skipped) ;;
    *) refuse "the lane 'lane' has the result '$result'; a result is success, failure, cancelled or skipped" ;;
  esac
  result_lane="$result"
done

if [ -z "${result_lane+set}" ]; then
  refuse "the lane 'lane' has no result; give lane=<result>"
fi

entries=""
for rule in $lane_rules; do
  case "$result_lane" in
    success) entry="{\"id\": \"crumbkit/$rule\", \"result\": \"pass\"}" ;;
    failure) entry="{\"id\": \"crumbkit/$rule\", \"result\": \"fail\", \"output\": \"the lane job failed; its log in this workflow run says why\"}" ;;
    *) entry="{\"id\": \"crumbkit/$rule\", \"result\": \"not_run\", \"code\": \"deadband::lanes::$result_lane\", \"message\": \"The lane job was $result_lane, so this run did not judge the rule.\"}" ;;
  esac
  entries="$entries${entries:+,
}    $entry"
done

printf '{\n  "schema": "trew/results/v1",\n  "rules": [\n%s\n  ]\n}\n' "$entries"
