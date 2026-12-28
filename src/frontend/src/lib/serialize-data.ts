import * as yaml from 'js-yaml';

export const serializeData = (data: unknown, format: 'json' | 'yaml' = 'yaml', options?: { sortKeys?: boolean }) => {
  try {
    if (format === 'yaml') {
      return yaml.dump(data, { noRefs: true, ...options });
    }
    return JSON.stringify(data, null, 2);
  } catch {
    return format === 'yaml' ? '# Error serializing YAML' : '// Error serializing JSON';
  }
};
