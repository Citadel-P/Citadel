import { containsCredential } from '@/lib/form-drafts';

export const parameterTypes = [
  { label: 'Text', value: 'string' },
  { label: 'Number', value: 'number' },
  { label: 'Boolean', value: 'boolean' },
  { label: 'List of text', value: 'string[]' },
];

export function typeLabel(type?: string) {
  return parameterTypes.find((option) => option.value === type)?.label ?? type;
}

export function initialValue(type: string) {
  switch (type) {
    case 'number':
      return 0;
    case 'boolean':
      return false;
    case 'string[]':
      return [];
    default:
      return '';
  }
}

const bytes = new TextEncoder();
function isText(value: unknown) {
  return (
    typeof value === 'string' &&
    !value.includes('\0') &&
    bytes.encode(value).length <= 4096 &&
    !containsCredential(value)
  );
}

export function parameterValueError(type: string, value: unknown) {
  switch (type) {
    case 'string':
      return isText(value) ? null : 'Enter public text of up to 4 KiB without credentials.';
    case 'number':
      return typeof value === 'number' && Math.abs(value) <= Number.MAX_SAFE_INTEGER
        ? null
        : 'Enter a finite number within the safe range.';
    case 'boolean':
      return typeof value === 'boolean' ? null : 'Choose true or false.';
    case 'string[]':
      return Array.isArray(value) && value.length <= 64 && value.every(isText)
        ? null
        : 'Enter a list of up to 64 public strings of at most 4 KiB each.';
    default:
      return 'Unknown input type.';
  }
}
