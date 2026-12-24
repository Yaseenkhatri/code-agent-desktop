import { useEffect, useRef, useState } from "react";
import type { ChatItem } from "../hooks/useAgent";
import { ApprovalCard } from "./ApprovalCard";
import { Markdown } from "./Markdown";

interface Props {
  items: ChatItem[];
  busy: boolean;
  status: string;
  disabled: boolean;
  placeholder: string;
  onSend: (prompt: string) => void;
  onCancel: () => void;
  onResolve: (approvalId: string, approved: boolean) => void;
}

const TOOL_LABELS: Record<string, string> = {
  list_files: "Listed",
  search: "Searched",
  read_file: "Read",
  edit_file: "Edited",
  run_command: "Ran",
};

function Item({
  item,
  onResolve,
  onContinue,
}: {
  item: ChatItem;
  onResolve: Props["onResolve"];
  /** Set only on the last item while idle, so the button never repeats. */
  onContinue?: () => void;
}) {
  switch (item.kind) {
    case "user":
      return (
        <div className="ml-auto max-w-[85%] whitespace-pre-wrap [overflow-wrap:anywhere] rounded-lg bg-sky-900/40 px-3 py-2 text-sm text-zinc-100">
          {item.text}
        </div>
      );
    case "assistant":
      return (
        <div className="min-w-0 max-w-[95%] [overflow-wrap:anywhere] text-sm leading-6 text-zinc-200">
          <Markdown text={item.text} />
          {item.open && <span className="ml-0.5 inline-block h-4 w-1.5 animate-pulse bg-zinc-400 align-middle" />}
        </div>
      );
    case "tool":
      return (
        <div className={`[overflow-wrap:anywhere] font-mono text-xs ${item.ok ? "text-zinc-500" : "text-red-400"}`}>
          {item.ok ? "✓" : "✗"} {TOOL_LABELS[item.name] ?? item.name} {item.summary}
        </div>
      );
    case "switch":
      return (
        <div className="min-w-0 rounded border border-sky-800/50 bg-sky-950/30 px-3 py-1.5 text-xs text-sky-300">
          Switched to <span className="font-mono [overflow-wrap:anywhere]">{item.model}</span>
          <div className="line-clamp-2 [overflow-wrap:anywhere] text-sky-400/70" title={item.reason}>
            Previous model: {item.reason}
          </div>
        </div>
      );
    case "approval":
      return <ApprovalCard request={item.request} status={item.status} onResolve={onResolve} />;
    case "notice":
      return (
        <div
          className={`rounded px-3 py-2 text-sm [overflow-wrap:anywhere] ${
            item.tone === "error" ? "bg-red-950/50 text-red-300" : "bg-zinc-800 text-zinc-300"
          }`}
        >
          {item.text}
          {item.canContinue && onContinue && (
            <button
              onClick={onContinue}
              className="ml-3 rounded bg-sky-600 px-2.5 py-1 text-xs font-medium text-white hover:bg-sky-500"
            >
              Continue
            </button>
          )}
        </div>
      );
  }
}

export function ChatView({ items, busy, status, disabled, placeholder, onSend, onCancel, onResolve }: Props) {
  const [draft, setDraft] = useState("");
  const bottom = useRef<HTMLDivElement>(null);

  useEffect(() => {
    bottom.current?.scrollIntoView({ block: "end" });
  }, [items]);

  const submit = () => {
    if (!draft.trim() || busy || disabled) return;
    onSend(draft);
    setDraft("");
  };

  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col">
      <div className="flex-1 space-y-3 overflow-x-hidden overflow-y-auto px-6 py-4">
        {items.length === 0 && (
          <div className="mt-24 text-center text-sm text-zinc-500">
            Ask the agent to explain, fix, or change code in your project.
          </div>
        )}
        {items.map((item, i) => (
          <Item
            key={i}
            item={item}
            onResolve={onResolve}
            onContinue={i === items.length - 1 && !busy ? () => onSend("continue") : undefined}
          />
        ))}
        {busy && status && <div className="animate-pulse text-xs text-zinc-500">{status}</div>}
        <div ref={bottom} />
      </div>

      <div className="border-t border-zinc-800 p-3">
        <div className="flex gap-2">
          <textarea
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey) {
                e.preventDefault();
                submit();
              }
            }}
            disabled={disabled}
            placeholder={placeholder}
            rows={3}
            className="flex-1 resize-none rounded-lg border border-zinc-700 bg-zinc-900 px-3 py-2 text-sm text-zinc-100 placeholder-zinc-500 outline-none focus:border-sky-600 disabled:opacity-50"
          />
          {busy ? (
            <button
              onClick={onCancel}
              className="self-end rounded-lg bg-red-700 px-4 py-2 text-sm font-medium text-white hover:bg-red-600"
            >
              Stop
            </button>
          ) : (
            <button
              onClick={submit}
              disabled={disabled || !draft.trim()}
              className="self-end rounded-lg bg-sky-600 px-4 py-2 text-sm font-medium text-white hover:bg-sky-500 disabled:opacity-40"
            >
              Send
            </button>
          )}
        </div>
        <div className="mt-1 text-xs text-zinc-600">Enter to send · Shift+Enter for a new line</div>
      </div>
    </div>
  );
}
