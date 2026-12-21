// Chat state driven by the Rust agent's events (agent:* in src-tauri/src/agent.rs).
import { useCallback, useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, type ApprovalRequest } from "../lib/api";

export type ChatItem =
  | { kind: "user"; text: string }
  | { kind: "assistant"; text: string; open: boolean }
  | { kind: "tool"; name: string; summary: string; ok: boolean }
  | { kind: "switch"; model: string; reason: string }
  | { kind: "approval"; request: ApprovalRequest; status: "pending" | "approved" | "rejected" }
  | { kind: "notice"; text: string; tone: "info" | "error"; canContinue?: boolean };

/** Start of the agent's error when one message used up its tool steps (agent.rs MAX_STEPS). */
const STEP_LIMIT_PREFIX = "Stopped after";

/** Closes the streaming assistant bubble, if one is open. */
function closeOpen(items: ChatItem[]): ChatItem[] {
  const last = items[items.length - 1];
  if (last?.kind === "assistant" && last.open) {
    return [...items.slice(0, -1), { ...last, open: false }];
  }
  return items;
}

export function useAgent(workspace: string | null) {
  const [items, setItems] = useState<ChatItem[]>([]);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState("");
  const [currentModel, setCurrentModel] = useState<string | null>(null);
  const [checkpoints, setCheckpoints] = useState(0);

  useEffect(() => {
    const subscriptions = [
      listen<string>("agent:token", ({ payload }) =>
        setItems((prev) => {
          const last = prev[prev.length - 1];
          if (last?.kind === "assistant" && last.open) {
            return [...prev.slice(0, -1), { ...last, text: last.text + payload }];
          }
          return [...prev, { kind: "assistant", text: payload, open: true }];
        }),
      ),
      // A model failed mid-answer; its partial text is thrown away.
      listen("agent:discard", () =>
        setItems((prev) => {
          const last = prev[prev.length - 1];
          return last?.kind === "assistant" && last.open ? prev.slice(0, -1) : prev;
        }),
      ),
      listen("agent:turn_break", () => setItems(closeOpen)),
      listen<{ key: string; reason: string | null }>("agent:model", ({ payload }) => {
        setCurrentModel(payload.key);
        const reason = payload.reason;
        if (reason) {
          setItems((prev) => [...closeOpen(prev), { kind: "switch", model: payload.key, reason }]);
        }
      }),
      listen<{ name: string; summary: string; ok: boolean }>("agent:tool", ({ payload }) =>
        setItems((prev) => [...closeOpen(prev), { kind: "tool", ...payload }]),
      ),
      listen<ApprovalRequest>("agent:approval_required", ({ payload }) =>
        setItems((prev) => [...closeOpen(prev), { kind: "approval", request: payload, status: "pending" }]),
      ),
      listen<string>("agent:status", ({ payload }) => setStatus(payload)),
      listen<number>("agent:checkpoints", ({ payload }) => setCheckpoints(payload)),
    ];
    return () => {
      subscriptions.forEach((p) => p.then((unlisten) => unlisten()));
    };
  }, []);

  const notice = (text: string, tone: "info" | "error", canContinue = false) =>
    setItems((prev) => [...closeOpen(prev), { kind: "notice", text, tone, canContinue }]);

  const send = useCallback(
    async (prompt: string) => {
      if (!workspace || busy || !prompt.trim()) return;
      setItems((prev) => [...closeOpen(prev), { kind: "user", text: prompt }]);
      setBusy(true);
      setStatus("Thinking…");
      try {
        await api.runAgentTurn(prompt, workspace);
      } catch (e) {
        const text = String(e);
        notice(text, "error", text.startsWith(STEP_LIMIT_PREFIX));
      } finally {
        setItems(closeOpen);
        setBusy(false);
        setStatus("");
      }
    },
    [workspace, busy],
  );

  const resolveApproval = useCallback(async (approvalId: string, approved: boolean) => {
    setItems((prev) =>
      prev.map((item) =>
        item.kind === "approval" && item.request.approval_id === approvalId
          ? { ...item, status: approved ? "approved" : "rejected" }
          : item,
      ),
    );
    await api.resolveApproval(approvalId, approved).catch(() => {});
  }, []);

  const undo = useCallback(async () => {
    try {
      const report = await api.undo();
      const parts = [
        report.restored.length && `restored ${report.restored.join(", ")}`,
        report.deleted.length && `deleted ${report.deleted.join(", ")}`,
      ].filter(Boolean);
      notice(`Undone: ${parts.join("; ") || "no files changed"}`, "info");
    } catch (e) {
      notice(String(e), "error");
    }
  }, []);

  const newChat = useCallback(async () => {
    await api.newSession();
    setItems([]);
    setCheckpoints(0);
  }, []);

  return {
    items,
    busy,
    status,
    currentModel,
    checkpoints,
    send,
    cancel: api.cancel,
    resolveApproval,
    undo,
    newChat,
  };
}
