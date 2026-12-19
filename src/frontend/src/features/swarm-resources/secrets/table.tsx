import type { SwarmSecretView } from '@/api/generated/api.types';
import { ConfigSecretTable, type ConfigSecretTableProps } from '../config-secret-table';

export const SecretsTable = (props: ConfigSecretTableProps<SwarmSecretView>) => (
  <ConfigSecretTable kind="secret" {...props} />
);
