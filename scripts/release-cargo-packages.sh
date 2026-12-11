#!/usr/bin/env bash
set -euo pipefail

packages=(svg-language-server svg-lint svg-format)
package_flags=()
for package in "${packages[@]}"; do
	package_flags+=(--package "$package")
done

check_tls() {
	local target=$1 graph
	graph=$(cargo tree --locked --target "$target" --edges normal,build --prefix none --format '{p}' "${package_flags[@]}") || return
	case "$target" in
		*-netbsd)
			if grep -Eq '^aws-lc-(rs|sys) ' <<<"$graph" || ! grep -Eq '^ring ' <<<"$graph"; then
				echo "$target: the release dependencies must include ring and exclude AWS-LC." >&2
				return 1
			fi
			;;
		*)
			if ! grep -Eq '^aws-lc-rs ' <<<"$graph" || ! grep -Eq '^aws-lc-sys ' <<<"$graph"; then
				echo "$target: the release dependencies must include AWS-LC." >&2
				return 1
			fi
			;;
	esac
	echo "$target: release TLS dependencies verified" >&2
}

if [[ "$1" == --all ]]; then
	targets=$(jq -er '.targets[].rust' distribution/npm/targets.json)
	while IFS= read -r target; do
		check_tls "$target"
	done <<<"$targets"
else
	check_tls "$1"
	(
		IFS=,
		echo "${packages[*]}"
	)
fi
