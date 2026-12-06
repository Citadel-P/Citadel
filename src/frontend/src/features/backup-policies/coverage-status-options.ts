import { Database, DatabaseBackup, DatabaseCheck, DatabaseX } from 'lucide-react';
export const backupStatusOptions = [
  { value: 'Protected', label: 'Protected', Icon: DatabaseCheck, color: 'text-status-success' },
  { value: 'Unprotected', label: 'Unprotected', Icon: DatabaseX, color: 'text-muted-foreground' },
  {
    value: 'Warning',
    label: 'Needs attention / partial coverage',
    Icon: DatabaseBackup,
    color: 'text-status-warning',
  },
  { value: 'Failed', label: 'Backup failed', Icon: DatabaseX, color: 'text-destructive' },
  { value: 'Unavailable', label: 'Coverage unavailable', Icon: Database, color: 'text-muted-foreground' },
  { value: 'NotApplicable', label: 'No eligible storage', Icon: Database, color: 'text-muted-foreground' },
];
