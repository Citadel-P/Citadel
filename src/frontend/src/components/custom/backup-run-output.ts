import type { LogEntry } from './log-viewer';

export type BackupOutput = string | LogEntry[];

type Transfer = { percent: number; bytes?: number; total?: number; files?: number };
type Retention = { kept: number; removed: number };

function count(value: unknown) {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0 ? value : undefined;
}

// Only accept complete Restic forget groups. Other commands also return JSON arrays.
function readRetention(groups: unknown[]): Retention | undefined {
  if (!groups.length) return;
  let kept = 0;
  let removed = 0;
  for (const group of groups) {
    if (!group || typeof group !== 'object' || !('keep' in group) || !('remove' in group)) return;
    if (group.keep !== null && !Array.isArray(group.keep)) return;
    if (group.remove !== null && !Array.isArray(group.remove)) return;
    kept += group.keep?.length ?? 0;
    removed += group.remove?.length ?? 0;
  }
  return { kept, removed };
}

// Output is diagnostic only. Even a complete transfer or Restic summary can't
// establish the outcome of retention, cleanup, other sources or the run itself.
export function readBackupOutput(output: BackupOutput, active: boolean) {
  let transfer: Transfer | undefined;
  let retention: Retention | undefined;
  let summary: Pick<Transfer, 'files' | 'bytes'> | undefined;
  let hasPartialReading = false;
  const notices = new Set<string>();
  const lines = typeof output === 'string' ? output.split('\n') : output;
  for (let i = lines.length - 1; i >= 0; i--) {
    const entry = lines[i];
    const line = (typeof entry === 'string' ? entry : entry.message).trim();
    if (/^(?:warning|error|fatal):/i.test(line)) notices.add(line);
    if (line.startsWith('[')) {
      if (retention || !line.includes('"keep"')) continue;
    } else if (!line.startsWith('{') || !line.includes('"message_type"')) continue;
    // Look back only within the current source. A small transfer can report
    // 100% as its only reading, even while the snapshot is still being saved.
    const readStatus = active && !summary && (!transfer || (transfer.percent === 100 && !hasPartialReading));
    if (!readStatus && /"message_type"\s*:\s*"status"/.test(line)) continue;
    try {
      const row = JSON.parse(line);
      if (Array.isArray(row)) {
        retention ??= readRetention(row);
      } else if (row.message_type === 'summary') {
        summary ??= { files: count(row.total_files_processed), bytes: count(row.total_bytes_processed) };
      } else if (row.message_type === 'status' && readStatus) {
        const fraction = row.percent_done;
        if (typeof fraction === 'number' && fraction >= 0 && fraction <= 1) {
          if (fraction > 0 && fraction < 1) hasPartialReading = true;
          transfer ??= {
            percent: Math.floor(fraction * 100),
            bytes: count(row.bytes_done),
            total: count(row.total_bytes),
            files: count(row.files_done),
          };
        }
      } else if (row.message_type === 'error' || row.message_type === 'warning') {
        const message = row.error?.message ?? row.error ?? row.message;
        if (typeof message === 'string' && message) notices.add(message);
      }
    } catch {
      // Plain text, omitted or truncated lines remain accessible in the technical log.
    }
  }
  return { transfer, hasPartialReading, retention, summary, notices: Array.from(notices).reverse() };
}
