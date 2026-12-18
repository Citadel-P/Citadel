import * as yaml from 'js-yaml';

export const serializeData = (data: unknown, format: 'json' | 'yaml' = 'yaml') => {
  try {
    if (format === 'yaml') {
      return yaml.dump(data, { noRefs: true });
    }
    return JSON.stringify(data, null, 2);
  } catch {
    return format === 'yaml' ? '# Error serializing YAML' : '// Error serializing JSON';
  }
};
