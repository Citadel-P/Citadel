import { parameterValueError } from '@/lib/parameters';
import { defaultsError, parameterError, parameters } from './contract';

it('allows undeclared arguments only without inputs and requires defaults on a schedule', () => {
  const inputs = parameters({ enabled: 'boolean', retries: 'number' });
  expect(defaultsError('{"other":{}}', [], true)).toBeNull();
  expect(defaultsError('{"other":{}}', inputs, false)).toContain('other');
  expect(defaultsError('{"enabled":false}', inputs, false)).toBeNull();
  expect(defaultsError('{"enabled":false}', inputs, true)).toContain('retries');
  expect(defaultsError('{"enabled":false,"retries":0}', inputs, true)).toBeNull();
});

it('rejects unsafe input names and permits names used by runtime outputs', () => {
  for (const name of [
    'api_Key',
    'pasSwoRd',
    'pass_phrase',
    'accessKey',
    'authorization',
    'PAT',
    'conStruct_or',
    '1st',
    'a'.repeat(65),
  ]) {
    expect(parameterError([{ name, type: 'string' }])).toBeTruthy();
  }
  const fields = parameters({ exitCode: 'number' });
  expect(parameterError(fields)).toBeNull();
});

it('bounds public text by UTF-8 bytes and rejects credentials, long lists and unsafe numbers', () => {
  expect(parameterValueError('string', 'é'.repeat(2048))).toBeNull();
  for (const text of ['é'.repeat(2049), 'a\0b', 'Bearer demo', 'token=sample']) {
    expect(parameterValueError('string', text)).toBeTruthy();
  }
  expect(parameterValueError('string[]', Array(65).fill('a'))).toBeTruthy();
  expect(parameterValueError('number', Number.MAX_SAFE_INTEGER + 1)).toBeTruthy();
});
