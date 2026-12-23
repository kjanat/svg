#!/usr/bin/env node
// @ts-check
// Verify that every configured version carrier matches the workspace version.

import { readFile } from 'node:fs/promises';
import { exit } from 'node:process';
import { carriers, workspaceVersion } from './carriers.mjs';

const version = workspaceVersion(await readFile('Cargo.toml', 'utf8'));

/** @type {string[]} */
const mismatches = [];
for (const carrier of carriers) {
	const source = await readFile(carrier.file, 'utf8');
	const matches = [...source.matchAll(carrier.pattern)];
	if (!matches.length) {
		mismatches.push(`${carrier.file}: version pattern not found`);
		continue;
	}
	for (const match of matches) {
		if (match.groups?.version !== carrier.value(version)) {
			mismatches.push(`${carrier.file}: ${match[0]} (workspace is ${version})`);
		}
	}
}

if (mismatches.length > 0) {
	console.error(`version carriers out of sync with workspace ${version}:`);
	for (const mismatch of mismatches) console.error(`  ${mismatch}`);
	exit(1);
}
console.log(`all version carriers match workspace ${version}`);
