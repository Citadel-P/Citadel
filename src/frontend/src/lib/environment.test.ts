import { expect, it } from 'vitest';
import { createEnvironmentParser } from './utils';

it('matches bare names without case and requires exact syntax in interpolated values', () => {
  const parse = createEnvironmentParser(['PORT', 'HOST'], 'deployment', true);
  expect(parse('port').references).toEqual([{ name: 'PORT', startColumn: 1, length: 4 }]);
  expect(parse('PORT=${PORT}').references).toEqual([{ name: 'PORT', startColumn: 6, length: 7 }]);
  expect(parse('PORT={PORT}').references).toEqual([]);
  expect(parse('MODE=prod').references).toEqual([]);
  expect(parse('URL=${HOST}:${PORT}').references).toEqual([
    { name: 'HOST', startColumn: 5, length: 7 },
    { name: 'PORT', startColumn: 13, length: 7 },
  ]);
  for (const line of ['X=${port}', 'X=${ PORT }', 'X=${', 'X=${}', 'X=${HOST']) {
    expect(parse(line).error).toBeTruthy();
  }
  expect(createEnvironmentParser([], 'deployment', false)('PORT').error).toBeNull();
});

it('skips escaped references and marks only unresolved names as missing once lookup is ready', () => {
  const parse = createEnvironmentParser(['HOST'], 'deployment', true);
  expect(parse('NAME=$${UNBOUND}').error).toBeNull();
  expect(parse('URL=$${HOST}:${PORT}').references).toEqual([{ name: 'PORT', startColumn: 14, length: 7 }]);
  expect(parse('URL=${host}').error).toContain('host');
});
