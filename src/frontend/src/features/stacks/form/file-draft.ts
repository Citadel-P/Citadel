import { useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { jwtDecode } from 'jwt-decode';
import type { StackFileView } from '@/api/generated/api.types';
import { AuthContext } from '@/features/auth/auth-context';
import { sanitizeDraft, useDraftUnloadWarning } from '@/lib/form-drafts';

export type HostFileEdit = { revision: string; original: string; content: string; kind?: string; encrypted?: boolean };
export type HostDraft = { target: string } & (
  { compose: string; files: StackFileView[] } | { edits: [string, HostFileEdit][] }
);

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

async function cipher(key: string, id: string, scope: string, files?: FileDraft[]) {
  // Bind the encrypted values to the exact file list, order, Stack and permissions.
  const metadata =
    files?.map(({ path, kind, project, revision, draftId }) => [path, kind, project, revision, draftId]) ?? 'host';
  const additionalData = new TextEncoder().encode(JSON.stringify([scope, metadata]));
  const algorithm = { name: 'AES-GCM', iv: bytes(id), additionalData };
  const secret = await crypto.subtle.importKey('raw', bytes(key), 'AES-GCM', false, ['encrypt', 'decrypt']);
  return { algorithm, secret };
}

function clearPrivateDraft(slot: string) {
  try {
    sessionStorage.removeItem(slot);
  } catch {
    // Tab storage may be disabled even when the shared draft is available.
  }
}

// FormBuilder owns the sanitized form and version. Keep a complete snapshot
// alongside the ciphertext so another tab can't replace its recovery metadata.
function stackDraftStorage(slot: string) {
  let pending: { id: string; form: string; encrypted?: string } | undefined;
  const draftId = (form: string) => {
    const { files, hostDraftId }: { files?: FileDraft[]; hostDraftId?: string } = JSON.parse(form).update;
    return hostDraftId ?? files?.find((file) => file.draftId)?.draftId;
  };
  return {
    getItem(key: string) {
      pending = undefined;
      let encrypted: string | undefined;
      try {
        const saved = sessionStorage.getItem(slot);
        if (saved?.startsWith('{')) pending = JSON.parse(saved);
        else if (saved) encrypted = saved;
      } catch {
        // Keep the masked fallback usable if tab storage is unavailable.
      }
      if (pending) return pending.form;
      // Remember the fallback's identity even if the tab lost its ciphertext.
      const form = localStorage.getItem(key);
      const id = form && draftId(form);
      if (form && id) pending = { id, form, encrypted };
      return form;
    },
    setItem(key: string, form: string) {
      const id = draftId(form);
      if (id) {
        if (pending?.id !== id) pending = { id, form };
        pending.form = form;
        if (pending.encrypted) {
          sessionStorage.setItem(slot, JSON.stringify(pending));
          return;
        }
      } else {
        pending = undefined;
      }
      // Keep the masked fallback so missing private contents block Save.
      localStorage.setItem(key, form);
    },
    removeItem(key: string) {
      clearPrivateDraft(slot);
      // A newer Compose edit in another tab can replace our masked fallback.
      if (pending) {
        const shared = localStorage.getItem(key);
        if (!shared || draftId(shared) !== pending.id) return;
      }
      localStorage.removeItem(key);
    },
    encrypted(id: string) {
      return pending?.id === id ? pending.encrypted : undefined;
    },
    commit(id: string, encrypted: string) {
      if (pending?.id !== id) throw new Error('Private draft metadata missing');
      pending.encrypted = encrypted;
      sessionStorage.setItem(slot, JSON.stringify(pending));
    },
  };
}

export function useFileDraft(storageKey: string | undefined, scope: string, draft?: FileDraft[], hostDraftId?: string) {
  const auth = useContext(AuthContext);
  const token = auth?.isAuthenticated ? auth.accessToken : undefined;
  const key = useMemo(() => sessionKey(token), [token]);
  const slot = storageKey && 'citadel:private-files:' + storageKey;
  const draftStorage = useMemo(() => (slot ? stackDraftStorage(slot) : undefined), [slot]);
  const [state, setState] = useState<{
    files?: StackFileView[];
    host?: HostDraft;
    status: 'saving' | 'saved' | 'failed' | 'missing';
  }>();
  const generation = useRef(0);
  // Never reuse live editor text after a change of identity or permissions.
  const [previous, setPrevious] = useState({ scope, key, generation: 0 });
  const scopeChanged = previous.scope !== scope || previous.key !== key;
  if (scopeChanged) {
    setPrevious({ scope, key, generation: previous.generation + 1 });
    setState(undefined);
  }
  // Ignore a pending write if this mounted editor switches Stack or login.
  useLayoutEffect(() => {
    generation.current++;
  }, [scope, key]);
  const id = hostDraftId ?? draft?.find((file) => file.draftId)?.draftId;
  const status = state?.status ?? (id ? ('restoring' as const) : undefined);

  useEffect(() => {
    if (status !== 'restoring' || !id) return;
    let cancelled = false;
    async function restore(id: string) {
      const encrypted = draftStorage?.encrypted(id);
      if (!key || !encrypted) throw new Error();
      const { algorithm, secret } = await cipher(key, id, scope, hostDraftId ? undefined : draft);
      const plain = await crypto.subtle.decrypt(algorithm, secret, bytes(encrypted));
      const recovered = JSON.parse(new TextDecoder().decode(plain));
      return hostDraftId ? { host: recovered as HostDraft } : { files: draft?.map((file, i) => recovered[i] ?? file) };
    }
    void restore(id).then(
      (contents) => {
        if (!cancelled) setState({ ...contents, status: 'saved' });
      },
      () => {
        if (!cancelled) setState({ status: 'missing' });
      },
    );
    return () => {
      cancelled = true;
    };
  }, [status, draft, hostDraftId, id, key, draftStorage, scope]);

  const clear = useCallback(() => {
    generation.current++;
    setState(undefined);
  }, []);

  // The form stores only a reference to private edits. Host files always
  // use the private path, including Compose YAML and its original text.
  const store = useCallback(
    (
      contents: { files?: StackFileView[]; host?: HostDraft },
      privateValues: (FileDraft | null)[] | HostDraft,
      masked?: FileDraft[],
    ) => {
      const current = ++generation.current;
      if (!draftStorage || !key || !crypto.subtle) {
        setState({ ...contents, status: 'failed' });
        return;
      }
      const nonce = base64(crypto.getRandomValues(new Uint8Array(12)));
      const safe = masked?.map((file, i) =>
        Array.isArray(privateValues) && privateValues[i] ? { ...file, draftId: nonce } : file,
      );
      setState({ ...contents, status: 'saving' });
      void (async () => {
        const { algorithm, secret } = await cipher(key, nonce, scope, safe);
        if (current !== generation.current) return;
        const encrypted = await crypto.subtle.encrypt(
          algorithm,
          secret,
          new TextEncoder().encode(JSON.stringify(privateValues)),
        );
        if (current !== generation.current) return;
        draftStorage.commit(nonce, base64(new Uint8Array(encrypted)));
        setState({ ...contents, status: 'saved' });
      })().catch(() => {
        if (current === generation.current) setState({ ...contents, status: 'failed' });
      });
      return { nonce, safe };
    },
    [key, scope, draftStorage],
  );

  const edit = useCallback(
    (files?: StackFileView[]) => {
      const masked = files?.map(draftFile);
      const privateFiles = files?.map((file, i) => (file.content != null && masked?.[i].content == null ? file : null));
      if (!files || !masked || !privateFiles?.some(Boolean)) {
        clear();
        if (slot) clearPrivateDraft(slot);
        return masked;
      }
      return store({ files }, privateFiles, masked)?.safe ?? masked;
    },
    [clear, slot, store],
  );

  const editHost = useCallback(
    (host?: HostDraft) => {
      if (host) return store({ host }, host)?.nonce ?? 'unsaved';
      clear();
      if (slot) clearPrivateDraft(slot);
    },
    [store, clear, slot],
  );

  useDraftUnloadWarning(status === 'saving' || status === 'failed');
  const files = useMemo(() => state?.files ?? draft?.map(withoutDraftId), [draft, state?.files]);
  return {
    files,
    host: state?.host,
    status,
    scopeChanged,
    edit,
    editHost,
    clear,
    draftStorage,
    accessGeneration: previous.generation,
  };
}
