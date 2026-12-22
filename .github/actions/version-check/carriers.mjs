// @ts-check
// The Beepboop configuration is the source of truth for release versions in
// the delegated preparation workflow and the local version check.

import { readFileSync } from 'node:fs';
import { fileURLToPath, URL } from 'node:url';

/**
 * @typedef {object} Carrier
 * @property {string} file Repo-relative path.
 * @property {RegExp} pattern First capture group is the version.
 */

/** @type {{ streams: { main: { versionFiles: { path: string; format: string; pattern?: string; template?: string }[] } } }} */
const configuration = JSON.parse(readFileSync(fileURLToPath(new URL('../../beepboop.json', import.meta.url)), 'utf8'));

/** @type {Carrier[]} */
export const carriers = configuration.streams.main.versionFiles.flatMap(rule => {
	// Beepboop rotates the changelog during publication.
	if (rule.format === 'keep-a-changelog') return [];
	if (rule.format !== 'text' || !rule.pattern || (rule.template !== undefined && rule.template !== '{version}')) {
		throw new Error(`Unsupported delegated version file rule: ${rule.path}`);
	}
	return [{ file: rule.path, pattern: new RegExp(rule.pattern, 'dgmu') }];
});

/**
 * The workspace version in the root Cargo.toml — the single source of truth.
 *
 * @param {string} cargoTomlSource
 * @returns {string}
 */
export function workspaceVersion(cargoTomlSource) {
	const match = cargoTomlSource.match(/\[workspace\.package\][\s\S]*?^version\s*=\s*"([^"]+)"/m);
	if (!match) {
		throw new Error('Cargo.toml is missing workspace.package.version');
	}
	return match[1];
}
