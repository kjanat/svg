#!/usr/bin/env bun
import { readFile, writeFile } from 'node:fs/promises';
import { pathToFileURL } from 'node:url';
import { carriers } from '../.github/actions/version-check/carriers.mjs';

// SemVer 2.0.0 grammar (https://semver.org/#is-there-a-suggested-regular-expression-regex-to-check-a-semver-string).
const numeric = String.raw`0|[1-9]\d*`;
const prereleaseId = String.raw`${numeric}|\d*[A-Za-z-][0-9A-Za-z-]*`;
const buildId = String.raw`[0-9A-Za-z-]+`;
const semver = new RegExp(
	String.raw`^(?:${numeric})\.(?:${numeric})\.(?:${numeric})`
		+ String.raw`(?:-(?:${prereleaseId})(?:\.(?:${prereleaseId}))*)?`
		+ String.raw`(?:\+${buildId}(?:\.${buildId})*)?$`,
);

export function isSemanticVersion(version: string): boolean {
	return semver.test(version);
}

export async function versionEdits(version: string): Promise<Map<string, string>> {
	if (!isSemanticVersion(version)) throw new Error('Expected a semantic version');
	const files = new Map<string, string>();
	for (const carrier of carriers) {
		const source = files.get(carrier.file) ?? await readFile(carrier.file, 'utf8');
		const matches = [...source.matchAll(carrier.pattern)];
		if (!matches.length) throw new Error(`Version pattern missing: ${carrier.file}`);
		let updated = source;
		for (const match of matches.reverse()) {
			const span = match.indices?.groups?.version;
			if (!span || span[0] === span[1]) throw new Error(`Version capture missing: ${carrier.file}`);
			updated = updated.slice(0, span[0]) + carrier.value(version) + updated.slice(span[1]);
		}
		files.set(carrier.file, updated);
	}
	return files;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
	const edits = await versionEdits(process.argv[2] ?? '');
	for (const [path, content] of edits) await writeFile(path, content);
}
