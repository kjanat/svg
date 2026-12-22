#!/usr/bin/env bun
/// <reference types="bun-types" />

import { error, log } from 'node:console';
import { relative } from 'node:path';
import { argv, cwd, exit } from 'node:process';
import { isSemanticVersion, versionEdits } from './release-version.ts';

const version = argv[2];
if (!version || !isSemanticVersion(version)) {
	error(`usage: ${relative(cwd(), import.meta.path)} <version>`);
	exit(1);
}

const status = (await Bun.$`git status --short`.text()).trim();
if (status !== '') {
	error('working tree must be clean before preparing a release');
	exit(1);
}

const tag = `v${version}`;
const tagRef = `refs/tags/${tag}`;
const tagCheck = await Bun.$`git rev-parse --verify ${tagRef}`.nothrow().quiet();
if (tagCheck.exitCode === 0) {
	error(`tag ${tag} already exists`);
	exit(1);
}

for (const [path, content] of await versionEdits(version)) {
	await Bun.write(path, content);
	log(`bumped: ${path}`);
}

await Bun.$`cargo check --workspace`;
await Bun.$`bun install --lockfile-only --ignore-scripts`;
await Bun.$`uv lock`;
await Bun.$`just generate-grammars`;
await Bun.$`just verify`;
await Bun.$`git add Cargo.toml Cargo.lock bun.lock uv.lock grammars editors/zed-svg/extension.toml tree-sitter.json`;
await Bun.$`git commit -m ${`chore(release): ${tag}`}`;
await Bun.$`git tag -s ${tag} -m ${tag}`;

const branch = (await Bun.$`git branch --show-current`.text()).trim();
log('release prepared locally');
log(`next: git push origin ${branch}`);
log(`next: git push origin ${tag}`);
