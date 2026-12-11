#!/usr/bin/env bash
set -euo pipefail

packages=(svg-language-server svg-lint svg-format)
if [[ "${1:-}" == x86_64-unknown-netbsd ]]; then
	args=()
	for package in "${packages[@]}"; do
		args+=(--package "$package")
	done
	graph=$(cargo tree --locked --target "$1" --edges normal,build --prefix none --format '{p}' "${args[@]}")
	if grep -Eq '^aws-lc-(rs|sys) ' <<<"$graph" || ! grep -Eq '^ring ' <<<"$graph"; then
		echo 'The NetBSD release package graph must use ring and exclude AWS-LC.' >&2
		exit 1
	fi
fi
(
	IFS=,
	echo "${packages[*]}"
)
