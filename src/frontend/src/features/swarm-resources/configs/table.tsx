import type { SwarmConfigView } from '@/api/generated/api.types';
import { ConfigSecretTable, type ConfigSecretTableProps } from '../config-secret-table';

export const ConfigsTable = (props: ConfigSecretTableProps<SwarmConfigView>) => (
  <ConfigSecretTable kind="config" {...props} />
);
