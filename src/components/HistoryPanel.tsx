import { useEffect, useState } from "react";
import { api, type SessionSummary } from "../lib/api";
import { CollapseButton } from "./SidebarRail";

interface Props {
  workspace: string | null;
  activeId: string | null;
  /** Changes whenever the list may be out of date. */
  version: number;
  busy: boolean;
  onOpen: (id: string) => void;
  onDelete: (id: string) => void;
  onCollapse: () => void;
}

const ALL_FOLDERS_KEY = "history.allFolders";

function timeAgo(ms: number, now: number): string {
  const minutes = Math.floor((now - ms) / 60_000);
  if (minutes < 1) return "just now";
  if (minutes < 60) return `${minutes} min ago`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours} h ago`;
  const days = Math.floor(hours / 24);
  if (days < 7) return `${days} d ago`;
  return new Date(ms).toLocaleDateString();
}

/** Last folder name of a path, for the "All folders" view. */
function folderName(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? path;
}

export function HistoryPanel({ workspace, activeId, version, busy, onOpen, onDelete, onCollapse }: Props) {
  const [sessions, setSessions] = useState<SessionSummary[]>([]);
  const [allFolders, setAllFolders] = useState(() => localStorage.getItem(ALL_FOLDERS_KEY) === "1");
  const [confirming, setConfirming] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const folder = allFolders ? undefined : (workspace ?? undefined);
    if (!allFolders && !workspace) {
      setSessions([]);
      return;
    }
    api
      .listSessions(folder)
      .then((list) => {
        setSessions(list);
        setError(null);
      })
      .catch((e) => setError(String(e)));
  }, [workspace, allFolders, version]);

  const toggleAll = (on: boolean) => {
    localStorage.setItem(ALL_FOLDERS_KEY, on ? "1" : "0");
    setAllFolders(on);
  };

  const now = Date.now();

  return (
    <aside className="flex w-64 shrink-0 flex-col border-r border-zinc-800 bg-zinc-950">
      <div className="flex items-center justify-between border-b border-zinc-800 px-3 py-2">
        <span className="text-xs font-medium text-zinc-300">Chats</span>
        <div className="flex items-center gap-2">
          <label className="flex cursor-pointer items-center gap-1.5 text-[11px] text-zinc-500">
            <input type="checkbox" checked={allFolders} onChange={(e) => toggleAll(e.target.checked)} />
            All folders
          </label>
          <CollapseButton side="left" onClick={onCollapse} />
        </div>
      </div>

      <div className="flex-1 overflow-y-auto overflow-x-hidden">
        {error && <div className="px-3 py-2 text-xs text-red-300">{error}</div>}
        {!error && sessions.length === 0 && (
          <div className="px-3 py-4 text-xs leading-5 text-zinc-500">
            {workspace || allFolders
              ? "No past chats yet. Chats are saved automatically."
              : "Open a project folder to see its chats."}
          </div>
        )}
        {sessions.map((s) => {
          const active = s.id === activeId;
          return (
            <div
              key={s.id}
              className={`group border-b border-zinc-900 px-3 py-2 ${active ? "bg-sky-950/40" : "hover:bg-zinc-900"}`}
              onMouseLeave={() => confirming === s.id && setConfirming(null)}
            >
              <button
                onClick={() => !active && onOpen(s.id)}
                disabled={busy && !active}
                className="block w-full text-left disabled:opacity-50"
                title={s.title}
              >
                <div className="line-clamp-2 text-xs leading-5 text-zinc-200 [overflow-wrap:anywhere]">
                  {s.title || "Untitled chat"}
                </div>
                <div className="mt-0.5 text-[11px] text-zinc-500">
                  {timeAgo(s.updated_at, now)} · {s.message_count} msg
                  {allFolders && <span className="ml-1 font-mono">· {folderName(s.workspace_dir)}</span>}
                </div>
              </button>
              <div className="mt-1 h-5 text-right">
                {confirming === s.id ? (
                  <button
                    onClick={() => {
                      setConfirming(null);
                      onDelete(s.id);
                    }}
                    className="rounded bg-red-700 px-2 text-[11px] text-white hover:bg-red-600"
                  >
                    Delete chat?
                  </button>
                ) : (
                  <button
                    onClick={() => setConfirming(s.id)}
                    disabled={busy && active}
                    className="invisible rounded px-2 text-[11px] text-zinc-500 hover:bg-zinc-800 hover:text-zinc-300 group-hover:visible disabled:opacity-40"
                  >
                    Delete
                  </button>
                )}
              </div>
            </div>
          );
        })}
      </div>
    </aside>
  );
}
