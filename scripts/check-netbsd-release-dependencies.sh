#!/usr/bin/env bash
set -euo pipefail

packages=$(jq -er '.binaries[] | select(type == "string" and length > 0)' distribution/npm/targets.json)
args=()
while IFS= read -r package; do
	args+=(--package "${package}")
done <<<"${packages}"

# AWS-LC requires getentropy, which the NetBSD 9 release sysroot lacks.
targets=$(jq -er '.targets[].rust | select(endswith("-netbsd"))' distribution/npm/targets.json)
while IFS= read -r target; do
	graph=$(cargo tree --locked --target "${target}" --edges normal,build --prefix none --format '{p}' "${args[@]}")
	if grep -Eq '^aws-lc-(rs|sys) ' <<<"${graph}" || ! grep -Eq '^ring ' <<<"${graph}"; then
		echo "${target}: release dependencies must include ring and exclude AWS-LC" >&2
		exit 1
	fi
done <<<"${targets}"
