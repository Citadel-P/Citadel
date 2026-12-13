import { createContext, type RefObject, useContext, useImperativeHandle, useLayoutEffect, useRef } from 'react';
import { toast } from 'sonner';

export type SaveNotice = (saved: unknown) => boolean;
export const SaveNoticeContext = createContext<RefObject<SaveNotice | null> | null>(null);

export function useSaveNotice<R>(
  title: string,
  pendingHint: ((resource: R) => string | undefined) | undefined,
  pending: boolean,
) {
  const noticeRef = useContext(SaveNoticeContext);
  const toastId = useRef<string | number | undefined>(undefined);

  useImperativeHandle(
    pendingHint ? noticeRef : null,
    () => (saved: unknown) => {
      if (toastId.current !== undefined) toast.dismiss(toastId.current);
      if (!saved || typeof saved !== 'object' || ('bindingStatus' in saved && saved.bindingStatus === 'Missing'))
        return false;
      if (!pendingHint?.(saved as R)) return false;

      toastId.current = toast.success('Configuration saved', {
        description: title === 'Apply' ? 'Apply changes to update the service.' : `${title} to apply your changes.`,
      });
      return true;
    },
    [pendingHint, title],
  );

  useLayoutEffect(
    () => () => {
      if (toastId.current !== undefined) toast.dismiss(toastId.current);
    },
    [pendingHint],
  );

  useLayoutEffect(() => {
    if (!pending && toastId.current !== undefined) toast.dismiss(toastId.current);
  }, [pending]);
}
