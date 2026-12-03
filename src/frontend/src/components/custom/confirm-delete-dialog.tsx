import { ResourceType } from '@/api/types';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { pluralize } from '@/lib/utils';
import { LoaderCircle } from 'lucide-react';

export interface ConfirmDeleteDialogProps {
  type: ResourceType;
  open: boolean;
  title?: string;
  description?: React.ReactNode;
  confirmLabel?: string;
  count: number;
  isPending: boolean;
  onOpenChange: (open: boolean) => void;
  onConfirm: () => void;
  children?: React.ReactNode;
}

export const ConfirmDeleteDialog = ({
  open,
  title = 'Confirm Deletion',
  description,
  confirmLabel = 'Delete',
  count,
  type: resourceName,
  isPending,
  onOpenChange,
  onConfirm,
  children,
}: ConfirmDeleteDialogProps) => (
  <Dialog open={open} onOpenChange={onOpenChange}>
    <DialogContent className="sm:max-w-150">
      <DialogHeader>
        <DialogTitle>{title}</DialogTitle>
        <DialogDescription>
          {description ? (
            description
          ) : count === 1 ? (
            <>Are you sure you want to delete this {resourceName.toLowerCase()}? This action cannot be undone.</>
          ) : (
            <>
              You&apos;re about to delete <span className="font-medium text-foreground">{count}</span>{' '}
              {pluralize(resourceName).toLocaleLowerCase()}. This action is permanent. Do you want to continue?
            </>
          )}
        </DialogDescription>
      </DialogHeader>

      {children && <div className="grid gap-4">{children}</div>}

      <DialogFooter>
        <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
          Cancel
        </Button>
        <Button type="button" variant="destructive" disabled={isPending} onClick={onConfirm}>
          {confirmLabel}
          {isPending && <LoaderCircle aria-hidden="true" className="animate-spin" />}
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
);
