// @ts-check
// The Beepboop configuration is the source of truth for release versions in
// the local release script and version check.

import { readFileSync } from 'node:fs';
import { fileURLToPath, URL } from 'node:url';

/**
 * @typedef {object} Carrier
 * @property {string} file Repo-relative path.
 * @property {RegExp} pattern Named version capture.
 * @property {(version: string) => string} value
 */

/** @type {{ streams: { main: { versionFiles: { path: string; format: string; pattern?: string; template?: string }[] } } }} */
const configuration = JSON.parse(readFileSync(fileURLToPath(new URL('../../beepboop.json', import.meta.url)), 'utf8'));

/** @type {Carrier[]} */
export const carriers = configuration.streams.main.versionFiles.flatMap(rule => {
	// Beepboop rotates the changelog during publication.
	if (rule.format === 'keep-a-changelog') return [];
	const template = rule.template ?? '{version}';
	const component = ['{major}', '{minor}', '{patch}'].indexOf(template);
	if (rule.format !== 'text' || !rule.pattern || (template !== '{version}' && component < 0)) {
		throw new Error(`Unsupported version file rule: ${rule.path}`);
	}
	return [{
		file: rule.path,
		pattern: new RegExp(rule.pattern, 'dgmu'),
		value: version => component < 0 ? version : version.split(/[.+-]/, 3)[component],
	}];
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
