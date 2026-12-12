import { useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { jwtDecode } from 'jwt-decode';
import type { StackFileView } from '@/api/generated/api.types';
import { AuthContext } from '@/features/auth/auth-context';
import { sanitizeDraft, useDraftUnloadWarning } from '@/lib/form-drafts';

type FileDraft = StackFileView & { draftId?: string };

export function withoutDraftId({ draftId: _id, ...file }: FileDraft): StackFileView {
  return file;
}

export function draftFile(file: StackFileView): StackFileView {
  if (file.content == null) return file;
  // Environment keys are arbitrary. Only simple references are safe in localStorage.
  const safe =
    file.kind === 'Environment'
      ? file.content.split(/\r?\n/).every((line) => /^\s*(?:[A-Za-z_]\w*\s*=\s*\${[A-Za-z_]\w*}\s*)?$/.test(line))
      : sanitizeDraft({ content: file.content }).content != null;
  if (safe) return file;
  return { path: file.path, project: file.project, kind: file.kind };
}

function sessionKey(token?: string) {
  if (!token) return;
  try {
    return jwtDecode<{ draft_key?: string }>(token).draft_key;
  } catch {
    return;
  }
}

function bytes(value: string) {
  return Uint8Array.from(atob(value), (c) => c.charCodeAt(0));
}

function base64(data: Uint8Array) {
  let text = '';
  for (let i = 0; i < data.length; i += 8192) text += String.fromCharCode(...data.subarray(i, i + 8192));
  return btoa(text);
}

async function cipher(key: string, id: string, scope: string, files: FileDraft[]) {
  // Bind the encrypted values to the exact file list, order, Stack and permissions.
  const metadata = files.map(({ path, kind, project, revision, draftId }) => [path, kind, project, revision, draftId]);
  const additionalData = new TextEncoder().encode(JSON.stringify([scope, metadata]));
  const algorithm = { name: 'AES-GCM', iv: bytes(id), additionalData };
  const secret = await crypto.subtle.importKey('raw', bytes(key), 'AES-GCM', false, ['encrypt', 'decrypt']);
  return { algorithm, secret };
}

// Only the nonce is shared with FormBuilder. File bodies and explicit links stay
// encrypted in this tab, and the key lives only in the authenticated session.
export function useFileDraft(storageKey: string | undefined, scope: string, draft?: FileDraft[]) {
  const auth = useContext(AuthContext);
  const token = auth?.isAuthenticated ? auth.accessToken : undefined;
  const key = useMemo(() => sessionKey(token), [token]);
  const slot = storageKey && 'citadel:private-files:' + storageKey;
  const [state, setState] = useState<{ files?: StackFileView[]; status: 'saving' | 'saved' | 'failed' | 'missing' }>();
  const generation = useRef(0);
  // Never reuse live editor text after a change of identity or permissions.
  const [previous, setPrevious] = useState({ scope, key });
  const scopeChanged = previous.scope !== scope || previous.key !== key;
  if (scopeChanged) {
    setPrevious({ scope, key });
    setState(undefined);
  }
  // Ignore a pending write if this mounted editor switches Stack or login.
  useLayoutEffect(() => {
    generation.current++;
  }, [scope, key]);
  const id = draft?.find((file) => file.draftId)?.draftId;
  const status = state?.status ?? (id ? ('restoring' as const) : undefined);

  useEffect(() => {
    if (status !== 'restoring' || !draft || !id) return;
    let cancelled = false;
    async function restore(draft: FileDraft[], id: string) {
      const encrypted = slot && sessionStorage.getItem(slot);
      if (!key || !encrypted) throw new Error();
      const { algorithm, secret } = await cipher(key, id, scope, draft);
      const plain = await crypto.subtle.decrypt(algorithm, secret, bytes(encrypted));
      const recovered: (StackFileView | null)[] = JSON.parse(new TextDecoder().decode(plain));
      return draft.map((file, i) => recovered[i] ?? file);
    }
    void restore(draft, id).then(
      (files) => {
        if (!cancelled) setState({ files, status: 'saved' });
      },
      () => {
        if (!cancelled) setState({ status: 'missing' });
      },
    );
    return () => {
      cancelled = true;
    };
  }, [status, draft, id, key, slot, scope]);

  const clear = useCallback(() => {
    generation.current++;
    setState(undefined);
    try {
      if (slot) sessionStorage.removeItem(slot);
    } catch {
      // Storage can be disabled. A new draft will always use a different nonce.
    }
  }, [slot]);

  const edit = useCallback(
    (files?: StackFileView[]) => {
      const masked = files?.map(draftFile);
      const privateFiles = files?.map((file, i) => (file.content != null && masked?.[i].content == null ? file : null));
      if (!files || !masked || !privateFiles?.some(Boolean)) {
        clear();
        return masked;
      }
      const current = ++generation.current;
      if (!slot || !key || !crypto.subtle) {
        setState({ files, status: 'failed' });
        return masked;
      }
      const nonce = base64(crypto.getRandomValues(new Uint8Array(12)));
      const safe = masked.map((file, i) => (privateFiles[i] ? { ...file, draftId: nonce } : file));
      setState({ files, status: 'saving' });
      void (async () => {
        const { algorithm, secret } = await cipher(key, nonce, scope, safe);
        if (current !== generation.current) return;
        const encrypted = await crypto.subtle.encrypt(
          algorithm,
          secret,
          new TextEncoder().encode(JSON.stringify(privateFiles)),
        );
        if (current !== generation.current) return;
        sessionStorage.setItem(slot, base64(new Uint8Array(encrypted)));
        setState({ files, status: 'saved' });
      })().catch(() => {
        if (current === generation.current) setState({ files, status: 'failed' });
      });
      return safe;
    },
    [clear, key, scope, slot],
  );

  useDraftUnloadWarning(status === 'saving' || status === 'failed');
  const files = useMemo(() => state?.files ?? draft?.map(withoutDraftId), [draft, state?.files]);
  return { files, status, scopeChanged, edit, clear };
}
