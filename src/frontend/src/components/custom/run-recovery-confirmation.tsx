import { useId, useState, type ReactNode } from 'react';
import { Button } from '@/components/ui/button';
import { DialogFooter } from '@/components/ui/dialog';
import { Checkbox } from '@/components/ui/checkbox';
import { Label } from '@/components/ui/label';
import { Textarea } from '@/components/ui/textarea';

export type RecoveryConfirmation = { reason: string; acknowledged: boolean };

export function RunRecoveryConfirmation({
  pending,
  acknowledgment,
  children,
  onCancel,
  onConfirm,
}: {
  pending: boolean;
  acknowledgment: string;
  children: ReactNode;
  onCancel: () => void;
  onConfirm: (confirmation: RecoveryConfirmation) => Promise<void>;
}) {
  const id = useId();
  const [reason, setReason] = useState('');
  const [acknowledged, setAcknowledged] = useState(false);
  const notes = reason.trim();
  return (
    <>
      <div className="space-y-2">
        <Label htmlFor={`${id}-reason`}>Resolution notes</Label>
        <Textarea
          id={`${id}-reason`}
          value={reason}
          maxLength={1000}
          disabled={pending}
          onChange={(event) => setReason(event.target.value)}
          placeholder="What did you verify or stop on the host?"
        />
      </div>
      <div className="flex items-start gap-2">
        <Checkbox
          id={`${id}-confirm`}
          checked={acknowledged}
          disabled={pending}
          onCheckedChange={(checked) => setAcknowledged(checked === true)}
        />
        <Label htmlFor={`${id}-confirm`} className="text-sm leading-relaxed">
          {acknowledgment}
        </Label>
      </div>

      {children}
      <DialogFooter>
        <Button variant="outline" disabled={pending} onClick={onCancel}>
          Cancel
        </Button>
        <Button
          disabled={pending || !acknowledged || !notes}
          onClick={() => void onConfirm({ reason: notes, acknowledged })}>
          {pending ? 'Resolving…' : 'Release capacity'}
        </Button>
      </DialogFooter>
    </>
  );
}
