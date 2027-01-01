import type { OperationReceiptView } from '@/api/generated/api.types';
import { OperationSheet } from '@/components/custom/task-sheet';
import { ReceiptOutput, useOperationLogs } from '@/components/custom/receipt-output';
import { OperationDetails } from './details';
import { active, type Row } from './model';

export function ReceiptDetail({
  row,
  receipt,
  refresh,
  remove,
}: {
  row: Row;
  receipt: OperationReceiptView;
  refresh: number;
  remove: () => void;
}) {
  const running = active(row);
  // Keep the log observer and loaded history alive while the user views a linked Activity.
  const output = useOperationLogs(receipt, running, refresh, remove);
  if (output.denied) return null;
  return (
    <OperationSheet>
      <OperationDetails row={row}>
        <ReceiptOutput output={output} status={row.status} running={running} pull={row.kind === 'pull'} />
        {receipt.releaseId && !receipt.activityId && (
          <p className="text-xs wrap-anywhere text-muted-foreground">Release {receipt.releaseId}</p>
        )}
      </OperationDetails>
    </OperationSheet>
  );
}
