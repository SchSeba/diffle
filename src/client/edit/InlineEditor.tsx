import { useEffect } from 'react';
import { create } from 'zustand';
import { api } from '@/client/api.js';
import { currentPath } from '@/client/model.js';
import { useStore } from '@/client/store.js';
import { Button } from '@/client/ui/Button.js';
import { TextArea } from '@/client/ui/TextArea.js';

type Draft = { path: string; original: string; identity: string; text: string };
type EditorState = { draft: Draft | null; busy: boolean; error: string | null };
const useEditor = create<EditorState>(() => ({ draft: null, busy: false, error: null }));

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
    const { contents, identity } = await api.editFile(path);
    useEditor.setState({ draft: { path, original: contents, identity, text: contents.replaceAll('\r\n', '\n') } });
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
  const dirty = !!draft && draft.text !== draft.original.replaceAll('\r\n', '\n');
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
        <div className="absolute top-10 right-0 bottom-0 z-20 flex w-1/2 flex-col border-l border-border bg-surface">
          <TextArea
            aria-label={`Edit ${draft.path}`}
            className="min-h-0 w-full flex-1 resize-none bg-surface p-3 font-mono"
            value={draft.text}
            onValueChange={(text) =>
              useEditor.setState((state) => ({ draft: state.draft ? { ...state.draft, text } : null }))
            }
            onKeyDown={(event) => {
              if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 's') {
                event.preventDefault();
                event.stopPropagation();
                void save();
              }
            }}
          />
        </div>
      )}
    </>
  );
}
