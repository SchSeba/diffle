import { useEffect, useState } from 'react';
import { create } from 'zustand';
import { api } from '@/client/api.js';
import { currentPath } from '@/client/model.js';
import { useStore } from '@/client/store.js';
import { Button } from '@/client/ui/Button.js';
import { CodeEditor } from './CodeEditor.js';
import type { LspDiagnostic } from '@/shared/protocol.js';

type Draft = { path: string; original: string; identity: string; text: string; base: string };
type EditorState = { draft: Draft | null; busy: boolean; error: string | null };
export const useEditor = create<EditorState>(() => ({ draft: null, busy: false, error: null }));

/** Open the current worktree file, or keep the draft until it is saved or discarded. */
export async function toggleInlineEditor(): Promise<void> {
  const { draft, busy } = useEditor.getState();
  if (busy) return;
  if (draft) {
    if (draft.text !== draft.original.replaceAll('\r\n', '\n') && !window.confirm('Discard unsaved edits?')) return;
    useEditor.setState({ draft: null, error: null });
    return;
  }
  const state = useStore.getState();
  const path = currentPath(state);
  if (!path || state.snapshot?.newSha !== 'worktree') {
    useEditor.setState({ error: 'Select a working-tree file to edit.' });
    return;
  }
  useEditor.setState({ busy: true, error: null });
  try {
    const [{ contents, identity }, base] = await Promise.all([
      api.editFile(path),
      api
        .file(path, 'old')
        .then((file) => (file.binary ? '' : file.contents))
        .catch(() => ''),
    ]);
    useEditor.setState({
      draft: { path, original: contents, identity, text: contents.replaceAll('\r\n', '\n'), base },
    });
  } catch (error) {
    useEditor.setState({ error: error instanceof Error ? error.message : String(error) });
  } finally {
    useEditor.setState({ busy: false });
  }
}

async function save(): Promise<void> {
  const { draft, busy } = useEditor.getState();
  if (!draft || busy || draft.text === draft.original.replaceAll('\r\n', '\n')) return;
  useEditor.setState({ busy: true, error: null });
  try {
    const { contents, identity } = await api.saveFile(draft.path, draft.original, draft.identity, draft.text);
    const current = useEditor.getState().draft;
    if (current?.path === draft.path) useEditor.setState({ draft: { ...current, original: contents, identity } });
  } catch (error) {
    useEditor.setState({ error: error instanceof Error ? error.message : String(error) });
  } finally {
    useEditor.setState({ busy: false });
  }
}

export function InlineEditor() {
  const { draft, busy, error } = useEditor();
  const lsp = useStore((s) => s.lsp);
  const [diagnostics, setDiagnostics] = useState<LspDiagnostic[]>([]);
  const dirty = !!draft && draft.text !== draft.original.replaceAll('\r\n', '\n');
  useEffect(() => {
    let live = true;
    setDiagnostics([]);
    if (draft && !dirty && lsp.enabled) {
      void api
        .lspDiagnostics(draft.path)
        .then(({ documents }) => {
          if (live)
            setDiagnostics(
              documents.filter((d) => d.text.replaceAll('\r\n', '\n') === draft.text).flatMap((d) => d.diagnostics),
            );
        })
        .catch(() => {});
    }
    return () => {
      live = false;
    };
  }, [draft, dirty, lsp]);
  useEffect(() => {
    if (!dirty || busy || error) return;
    const timer = window.setTimeout(() => void save(), 300);
    return () => window.clearTimeout(timer);
  }, [dirty, busy, error, draft?.path]);
  useEffect(() => {
    const warn = (event: BeforeUnloadEvent) => {
      if (dirty) event.preventDefault();
    };
    window.addEventListener('beforeunload', warn);
    return () => window.removeEventListener('beforeunload', warn);
  }, [dirty]);
  return (
    <>
      <div className="flex items-center gap-2 border-b border-border bg-hover px-3 py-1">
        <Button onClick={() => void toggleInlineEditor()} disabled={busy} aria-pressed={!!draft}>
          {draft ? 'Lock' : 'Unlock editing'}
        </Button>
        {draft && (
          <>
            <span>
              {draft.path}
              {dirty ? ' • Unsaved' : ''}
            </span>
            <Button onClick={() => void save()} disabled={busy || !dirty}>
              Save
            </Button>
          </>
        )}
        {error && <span role="alert">{error}</span>}
      </div>
      {draft && (
        <div className="flex min-h-0 flex-1 flex-col bg-surface">
          <CodeEditor
            diagnostics={diagnostics}
            base={draft.base}
            path={draft.path}
            text={draft.text}
            saved={!dirty}
            onChange={(text) =>
              useEditor.setState((state) => ({ draft: state.draft ? { ...state.draft, text } : null }))
            }
            onSave={() => void save()}
          />
        </div>
      )}
    </>
  );
}
