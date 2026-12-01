import { Shield, ShieldAlert, ShieldCheck, ShieldOff, ShieldX } from 'lucide-react';
export const backupStatusOptions = [
  { value: 'Protected', label: 'Protected', Icon: ShieldCheck, color: 'text-status-success' },
  { value: 'Unprotected', label: 'Unprotected', Icon: ShieldOff, color: 'text-status-warning' },
  {
    value: 'Warning',
    label: 'Needs attention / partial coverage',
    Icon: ShieldAlert,
    color: 'text-status-warning',
  },
  { value: 'Failed', label: 'Backup failed', Icon: ShieldX, color: 'text-destructive' },
  { value: 'Unavailable', label: 'Coverage unavailable', Icon: Shield, color: 'text-muted-foreground' },
  { value: 'NotApplicable', label: 'No eligible storage', Icon: Shield, color: 'text-muted-foreground' },
];
