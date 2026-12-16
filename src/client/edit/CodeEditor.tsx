import { useEffect, useMemo, useRef, useState } from 'react';
import { CodeLine, highlightLines, type HlToken } from '@/client/lsp/highlight.js';
import { reviewGeometry } from '@/client/review/geometry.js';
import { useRemPx } from '@/client/scale.js';
import { useStore } from '@/client/store.js';
import { TextArea } from '@/client/ui/TextArea.js';
import type { LspDiagnostic } from '@/shared/protocol.js';

/** A native textarea supplies editing and selection; the matching layer supplies code colors and gutters. */
export function CodeEditor({
  diagnostics,
  base,
  path,
  text,
  saved,
  onChange,
  onSave,
}: {
  diagnostics: LspDiagnostic[];
  base: string;
  path: string;
  text: string;
  saved: boolean;
  onChange: (text: string) => void;
  onSave: () => void;
}) {
  const theme = useStore((s) => s.theme);
  const size = useStore((s) => s.config.editorFontSize);
  const loaded = useStore((s) => s.loaded[path]);
  const rem = useRemPx();
  const geometry = reviewGeometry(rem, size);
  const fontSize = size ?? Math.round(rem * 0.8125);
  const lines = useMemo(() => text.split('\n'), [text]);
  const [highlight, setHighlight] = useState<{ text: string; rows: HlToken[][] } | null>(null);
  const layer = useRef<HTMLDivElement>(null);
  const gutter = useRef<HTMLDivElement>(null);
  const baseline = useRef<HTMLDivElement>(null);
  const baseLines = useMemo(() => base.replaceAll('\r\n', '\n').split('\n'), [base]);
  const [baseRows, setBaseRows] = useState<HlToken[][] | null>(null);
  useEffect(() => {
    let live = true;
    void highlightLines(baseLines, path, theme)
      .then((rows) => {
        if (live) setBaseRows(rows);
      })
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [baseLines, path, theme]);
  useEffect(() => {
    let live = true;
    void highlightLines(lines, path, theme)
      .then((rows) => {
        if (live) setHighlight({ text, rows });
      })
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [lines, path, text, theme]);
  const changed = useMemo(() => {
    const result = new Set<number>();
    if (saved && loaded?.kind === 'diff') {
      for (const hunk of loaded.fileDiff.hunks) {
        let line = hunk.additionStart;
        for (const part of hunk.hunkContent) {
          const count = part.type === 'change' ? part.additions : part.lines;
          if (part.type === 'change') for (let i = 0; i < count; i++) result.add(line + i);
          line += count;
        }
      }
    }
    return result;
  }, [loaded, saved]);
  const metrics = { fontSize, lineHeight: `${geometry.itemMetrics.lineHeight}px`, tabSize: 4 };
  return (
    <div className="relative flex min-h-0 flex-1 overflow-hidden font-mono" style={metrics}>
      <div
        ref={baseline}
        aria-label={`Base ${path}`}
        className="w-1/2 overflow-x-auto overflow-y-hidden border-r border-border whitespace-pre text-foreground"
      >
        {baseLines.map((line, i) => (
          <div key={i} className="flex">
            <span className="w-14 shrink-0 border-r border-border bg-hover pr-2 text-right text-muted">{i + 1}</span>
            <span>
              <CodeLine tokens={baseRows?.[i]} fallback={line} />
              {'\u200b'}
            </span>
          </div>
        ))}
      </div>
      <div className="relative flex min-h-0 w-1/2 overflow-hidden">
        <div
          className="w-14 shrink-0 overflow-hidden border-r border-border bg-hover text-right text-muted"
          aria-hidden="true"
        >
          <div ref={gutter}>
            {lines.map((_, i) => (
              <div
                key={i}
                className={
                  changed.has(i + 1) ? 'border-l-2 border-l-add pr-2 text-add' : 'border-l-2 border-l-transparent pr-2'
                }
              >
                {i + 1}
                {diagnostics.some((d) => d.line === i + 1) ? ' !' : ''}
              </div>
            ))}
          </div>
        </div>
        <div className="relative min-w-0 flex-1 overflow-hidden">
          <div
            ref={layer}
            aria-hidden="true"
            className="pointer-events-none absolute inset-0 overflow-hidden p-0 whitespace-pre text-foreground"
          >
            {lines.map((line, i) => (
              <div key={i}>
                <CodeLine tokens={highlight?.text === text ? highlight.rows[i] : undefined} fallback={line} />
                {'\u200b'}
              </div>
            ))}
          </div>
          <TextArea
            aria-label={`Edit ${path}`}
            className="absolute inset-0 h-full w-full resize-none overflow-auto border-0 bg-transparent p-0 text-transparent outline-none"
            style={{ ...metrics, caretColor: 'var(--fg)', WebkitTextFillColor: 'transparent' }}
            spellCheck={false}
            wrap="off"
            value={text}
            onValueChange={onChange}
            onScroll={(event) => {
              const { scrollTop, scrollLeft } = event.currentTarget;
              if (layer.current) {
                layer.current.scrollTop = scrollTop;
                layer.current.scrollLeft = scrollLeft;
              }
              if (baseline.current) baseline.current.scrollTop = scrollTop;
              if (gutter.current) gutter.current.style.transform = `translateY(-${scrollTop}px)`;
            }}
            onKeyDown={(event) => {
              if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 's') {
                event.preventDefault();
                event.stopPropagation();
                onSave();
              }
            }}
          />
        </div>
      </div>
      {diagnostics.length > 0 && (
        <div className="absolute right-0 bottom-0 max-h-32 overflow-auto bg-surface p-2 text-warn" role="status">
          {diagnostics.map((d, i) => (
            <div key={i} className={d.severity === 1 ? 'text-danger' : 'text-warn'}>
              {d.severity === 1 ? 'Error' : 'Warning'} · Line {d.line}: {d.message}
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
