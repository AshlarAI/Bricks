// Palette logic: which `/` commands match a draft, completion, highlight moves.
// The registry here is a fixture shaped like the engine's list (names, aliases, args).
import { describe, expect, it } from 'vitest';
import type { SlashCommandInfo } from '../../src/lib/ipc/bindings/SlashCommandInfo';
import {
	buildPaletteItems,
	completeLine,
	filterCommands,
	filterSkills,
	isExactName,
	moveIndex,
	paletteQuery,
	usageLine
} from '../../src/lib/features/commands/palette';
import type { SkillChoice } from '../../src/lib/features/composer/skills';

const REGISTRY: SlashCommandInfo[] = [
	{ name: 'model', aliases: ['m'], args: '[provider/model [profile]]', description: 'model', description_fr: 'modèle' },
	{ name: 'effort', aliases: [], args: '[profile id | default]', description: 'effort', description_fr: 'effort' },
	{ name: 'search', aliases: ['s'], args: '<text> | re:<regex>', description: 'search', description_fr: 'recherche' },
	{ name: 'agents', aliases: [], args: '[search words] | reload', description: 'agents', description_fr: 'agents' },
	{ name: 'skill', aliases: [], args: '<name> <request>', description: 'skill', description_fr: 'skill' },
	{ name: 'skills', aliases: [], args: '[search words]', description: 'skills', description_fr: 'skills' },
	{ name: 'changes', aliases: [], args: '<changeset id> inspect', description: 'changes', description_fr: 'changes' },
	{ name: 'jobs', aliases: [], args: '[stop <job id>]', description: 'jobs', description_fr: 'jobs' },
	{ name: 'memory', aliases: [], args: '', description: 'memory', description_fr: 'mémoire' },
	{ name: 'context', aliases: ['ctx'], args: '', description: 'context', description_fr: 'contexte' },
	{ name: 'cost', aliases: ['usage'], args: '', description: 'cost', description_fr: 'coût' },
	{ name: 'compact', aliases: [], args: '', description: 'compact', description_fr: 'compacter' },
	{ name: 'clear', aliases: [], args: '', description: 'clear', description_fr: 'vider' },
	{ name: 'help', aliases: ['?'], args: '', description: 'help', description_fr: 'aide' },
	{ name: 'quit', aliases: ['exit', 'q'], args: '', description: 'quit', description_fr: 'quitter' }
];

const names = (list: SlashCommandInfo[]) => list.map((c) => c.name);

describe('paletteQuery', () => {
	it('is the typed name of a bare command line', () => {
		expect(paletteQuery('/')).toBe('');
		expect(paletteQuery('/comp')).toBe('comp');
		expect(paletteQuery('/?')).toBe('?');
	});

	it('is null once the line has arguments, a line break, or no slash', () => {
		expect(paletteQuery('/skill review')).toBeNull();
		expect(paletteQuery('/search ')).toBeNull();
		expect(paletteQuery('/a\nb')).toBeNull();
		expect(paletteQuery('bonjour')).toBeNull();
		expect(paletteQuery(' /memory')).toBeNull();
	});
});

describe('filterCommands', () => {
	it('lists every command, in registry order, for an empty name', () => {
		expect(names(filterCommands(REGISTRY, ''))).toEqual(REGISTRY.map((c) => c.name));
	});

	it('puts an exact alias first', () => {
		expect(names(filterCommands(REGISTRY, 'm'))[0]).toBe('model');
		expect(names(filterCommands(REGISTRY, 'ctx'))[0]).toBe('context');
		expect(names(filterCommands(REGISTRY, '?'))).toEqual(['help']);
		expect(names(filterCommands(REGISTRY, 'q'))[0]).toBe('quit');
	});

	it('ranks an exact name above name prefixes, and name prefixes above alias prefixes', () => {
		// `skill` is exact, `skills` is a name prefix.
		expect(names(filterCommands(REGISTRY, 'skill'))).toEqual(['skill', 'skills']);
		// `cost` is a name prefix of `co` (with `compact` and `context`); `usage` is not matched.
		expect(names(filterCommands(REGISTRY, 'co'))).toEqual(['context', 'cost', 'compact']);
		// `us` only matches the alias `usage` of cost.
		expect(names(filterCommands(REGISTRY, 'us'))).toEqual(['cost']);
	});

	it('matches case-insensitively and returns nothing for an unknown name', () => {
		expect(names(filterCommands(REGISTRY, 'MEM'))).toEqual(['memory']);
		expect(filterCommands(REGISTRY, 'zzz')).toEqual([]);
	});
});

describe('isExactName', () => {
	const model = REGISTRY[0];
	it('accepts the name and the aliases only', () => {
		expect(isExactName('model', model)).toBe(true);
		expect(isExactName('m', model)).toBe(true);
		expect(isExactName('M', model)).toBe(true);
		expect(isExactName('mo', model)).toBe(false);
	});
});

describe('completeLine and usageLine', () => {
	it('adds a space only when the command takes arguments', () => {
		expect(completeLine(REGISTRY[4])).toBe('/skill ');
		expect(completeLine(REGISTRY[8])).toBe('/memory');
	});

	it('shows the usage with the argument syntax', () => {
		expect(usageLine(REGISTRY[4])).toBe('/skill <name> <request>');
		expect(usageLine(REGISTRY[8])).toBe('/memory');
	});

	it('completes /browser with a trailing space because it accepts an optional task', () => {
		const browserCmd: SlashCommandInfo = {
			name: 'browser',
			aliases: [],
			args: '[task]',
			description: 'Invoke the browser agent for web tasks',
			description_fr: 'Invoquer l’agent navigateur pour des tâches web',
		};
		expect(completeLine(browserCmd)).toBe('/browser ');
	});
});

describe('filterSkills and buildPaletteItems', () => {
	const SKILLS: SkillChoice[] = [
		{ name: 'pdf-reader', source: 'user', description: 'Read PDF files', active: false },
		{ name: 'commit', source: 'user', description: 'Create git commits', active: true },
		{ name: 'code-review', source: 'user', description: 'Review pull requests', active: false },
	];

	it('filters skills by exact name, prefix, substring, or description', () => {
		expect(filterSkills(SKILLS, '').map((s) => s.name)).toEqual(['pdf-reader', 'commit', 'code-review']);
		expect(filterSkills(SKILLS, 'com').map((s) => s.name)).toEqual(['commit']);
		expect(filterSkills(SKILLS, 'review').map((s) => s.name)).toEqual(['code-review']);
		expect(filterSkills(SKILLS, 'git').map((s) => s.name)).toEqual(['commit']);
		expect(filterSkills(SKILLS, 'nonexistent')).toEqual([]);
	});

	it('combines filtered commands and skills into discriminated PaletteItems', () => {
		const items = buildPaletteItems(REGISTRY, SKILLS, 'co');
		expect(items.map((item) => (item.kind === 'command' ? `cmd:${item.cmd.name}` : `skill:${item.skill.name}`))).toEqual([
			'cmd:context',
			'cmd:cost',
			'cmd:compact',
			'skill:commit',
			'skill:code-review',
		]);
	});

	it('puts skills first on a partial /skills query and preserves the exact command', () => {
		const catalog: SkillChoice[] = [
			{ name: 'create-skills', source: 'builtin', description: 'Create reusable skills', active: false },
		];
		expect(buildPaletteItems(REGISTRY, catalog, 'SK').map((item) => item.kind))
			.toEqual(['skill', 'command', 'command']);
		expect(buildPaletteItems(REGISTRY, catalog, 'skills').map((item) => item.kind))
			.toEqual(['command', 'skill']);
	});
});

describe('moveIndex', () => {
	it('moves and wraps around in both directions', () => {
		expect(moveIndex(0, 1, 3)).toBe(1);
		expect(moveIndex(2, 1, 3)).toBe(0);
		expect(moveIndex(0, -1, 3)).toBe(2);
	});

	it('stays at 0 when there is nothing to highlight', () => {
		expect(moveIndex(0, 1, 0)).toBe(0);
		expect(moveIndex(0, -1, 0)).toBe(0);
	});
});
