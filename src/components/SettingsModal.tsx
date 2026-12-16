import { useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { api, PROVIDER_KEY_URLS, PROVIDER_LABELS, type ProviderId, type Settings } from "../lib/api";

interface Props {
  settings: Settings;
  onClose: () => void;
  onChanged: () => void;
}

export function SettingsModal({ settings, onClose, onChanged }: Props) {
  const [drafts, setDrafts] = useState<Partial<Record<ProviderId, string>>>({});
  const [saving, setSaving] = useState<ProviderId | null>(null);
  const [message, setMessage] = useState<{ text: string; error: boolean } | null>(null);

  const save = async (provider: ProviderId, key: string) => {
    setSaving(provider);
    setMessage(null);
    try {
      const result = await api.setApiKey(provider, key);
      setDrafts((d) => ({ ...d, [provider]: "" }));
      setMessage(
        result.errors.length
          ? { text: result.errors.join("; "), error: true }
          : { text: `Saved. ${result.chain.length} free models available.`, error: false },
      );
      onChanged();
    } catch (e) {
      setMessage({ text: String(e), error: true });
    } finally {
      setSaving(null);
    }
  };

  const toggleAutoApprove = async (enabled: boolean) => {
    await api.setAutoApproveEdits(enabled);
    onChanged();
  };

  return (
    <div className="fixed inset-0 z-10 flex items-center justify-center bg-black/60" onClick={onClose}>
      <div
        className="w-[520px] max-w-[95vw] rounded-xl border border-zinc-800 bg-zinc-900 p-5 shadow-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="mb-4 flex items-center justify-between">
          <h2 className="text-base font-medium text-zinc-100">Settings</h2>
          <button onClick={onClose} className="text-zinc-500 hover:text-zinc-200">
            ✕
          </button>
        </div>

        <h3 className="mb-1 text-sm font-medium text-zinc-300">API keys</h3>
        <p className="mb-3 text-xs text-zinc-500">
          Keys are stored in your OS keychain. Groq and OpenRouter both have free tiers; add both so the agent
          can switch when one hits its limit.
        </p>

        <div className="space-y-3">
          {settings.providers
            .filter((p) => p.needs_key)
            .map((p) => {
              const url = PROVIDER_KEY_URLS[p.id];
              return (
                <div key={p.id}>
                  <div className="mb-1 flex items-center justify-between text-xs">
                    <span className="text-zinc-300">
                      {PROVIDER_LABELS[p.id]}
                      {!p.free && <span className="ml-1 text-zinc-500">(paid, not used automatically)</span>}
                    </span>
                    <span className="flex gap-3">
                      {p.has_key && <span className="text-emerald-400">Key saved</span>}
                      {url && (
                        <button onClick={() => openUrl(url)} className="text-sky-400 hover:underline">
                          Get a key
                        </button>
                      )}
                    </span>
                  </div>
                  <div className="flex gap-2">
                    <input
                      type="password"
                      value={drafts[p.id] ?? ""}
                      onChange={(e) => setDrafts((d) => ({ ...d, [p.id]: e.target.value }))}
                      placeholder={p.has_key ? "Enter a new key to replace it" : "Paste API key"}
                      className="flex-1 rounded border border-zinc-700 bg-zinc-950 px-2 py-1.5 font-mono text-xs text-zinc-100 outline-none focus:border-sky-600"
                    />
                    <button
                      onClick={() => save(p.id, drafts[p.id] ?? "")}
                      disabled={saving !== null || !(drafts[p.id] ?? "").trim()}
                      className="rounded bg-sky-600 px-3 text-xs font-medium text-white hover:bg-sky-500 disabled:opacity-40"
                    >
                      {saving === p.id ? "Saving…" : "Save"}
                    </button>
                    {p.has_key && (
                      <button
                        onClick={() => save(p.id, "")}
                        disabled={saving !== null}
                        className="rounded px-2 text-xs text-zinc-400 hover:bg-zinc-800"
                      >
                        Remove
                      </button>
                    )}
                  </div>
                </div>
              );
            })}
        </div>
        <p className="mt-3 text-xs text-zinc-500">
          Ollama needs no key: if it is running locally, its models are added when you refresh.
        </p>

        {message && (
          <div className={`mt-3 rounded px-3 py-2 text-xs ${message.error ? "bg-red-950/50 text-red-300" : "bg-emerald-950/40 text-emerald-300"}`}>
            {message.text}
          </div>
        )}

        <h3 className="mb-2 mt-5 text-sm font-medium text-zinc-300">Approvals</h3>
        <label className="flex cursor-pointer items-start gap-2 text-xs text-zinc-400">
          <input
            type="checkbox"
            checked={settings.auto_approve_edits}
            onChange={(e) => toggleAutoApprove(e.target.checked)}
            className="mt-0.5"
          />
          <span>
            Apply file edits without asking. Every edit is checkpointed, so Undo still works. Commands always ask
            first.
          </span>
        </label>
      </div>
    </div>
  );
}
