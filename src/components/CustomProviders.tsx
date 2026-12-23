import { useEffect, useState } from "react";
import { api, type CustomProviderInfo, type ProviderId } from "../lib/api";

interface Props {
  /** Called after a provider was added, changed or removed. */
  onChanged: () => void;
}

const MAX_CUSTOM = 3;

interface Draft {
  /** Set when editing a saved provider. */
  id?: ProviderId;
  name: string;
  baseUrl: string;
  key: string;
  /** Editing only: remove the saved key instead of keeping it. */
  clearKey: boolean;
}

const EMPTY: Draft = { name: "", baseUrl: "", key: "", clearKey: false };

const inputClass =
  "w-full rounded border border-zinc-700 bg-zinc-950 px-2 py-1.5 text-xs text-zinc-100 outline-none focus:border-sky-600";

/** Settings section for user-added OpenAI-compatible providers. */
export function CustomProviders({ onChanged }: Props) {
  const [list, setList] = useState<CustomProviderInfo[]>([]);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [busy, setBusy] = useState(false);
  const [confirmRemove, setConfirmRemove] = useState<ProviderId | null>(null);
  const [message, setMessage] = useState<{ text: string; error: boolean } | null>(null);

  const load = () => api.listCustomProviders().then(setList).catch((e) => setMessage({ text: String(e), error: true }));
  useEffect(() => {
    load();
  }, []);

  const save = async () => {
    if (!draft) return;
    setBusy(true);
    setMessage(null);
    try {
      // Empty key field: keep the saved key when editing, none when adding.
      const key = draft.clearKey ? "" : draft.key.trim() || (draft.id ? undefined : "");
      const r = await api.saveCustomProvider({ id: draft.id, name: draft.name, baseUrl: draft.baseUrl, key });
      setMessage({
        text: `${draft.id ? "Saved" : "Added"} ${draft.name.trim()}: ${r.models} models.${
          r.refresh.errors.length ? ` Some providers could not be reached: ${r.refresh.errors.join("; ")}` : ""
        }`,
        error: false,
      });
      setDraft(null);
      await load();
      onChanged();
    } catch (e) {
      setMessage({ text: String(e), error: true });
    } finally {
      setBusy(false);
    }
  };

  const remove = async (p: CustomProviderInfo) => {
    setBusy(true);
    setMessage(null);
    try {
      await api.removeCustomProvider(p.id);
      setMessage({ text: `Removed ${p.name} and its key.`, error: false });
      if (draft?.id === p.id) setDraft(null);
      await load();
      onChanged();
    } catch (e) {
      setMessage({ text: String(e), error: true });
    } finally {
      setBusy(false);
      setConfirmRemove(null);
    }
  };

  return (
    <div>
      <h3 className="mb-1 mt-5 text-sm font-medium text-zinc-300">Custom providers</h3>
      <p className="mb-3 text-xs text-zinc-500">
        Add any OpenAI-compatible service, or a local server such as LM Studio. The app checks its model list
        before saving. Keys go to your OS keychain.
      </p>

      {list.length > 0 && (
        <ul className="mb-3 divide-y divide-zinc-800 rounded border border-zinc-800">
          {list.map((p) => (
            <li key={p.id} className="flex items-center gap-2 px-3 py-2 text-xs">
              <div className="min-w-0 flex-1">
                <div className="text-zinc-200">{p.name}</div>
                <div className="truncate font-mono text-[11px] text-zinc-500" title={p.base_url}>
                  {p.base_url} · {p.has_key ? "key saved" : "no key"}
                </div>
              </div>
              <button
                onClick={() => setDraft({ id: p.id, name: p.name, baseUrl: p.base_url, key: "", clearKey: false })}
                disabled={busy}
                className="rounded px-2 py-0.5 text-zinc-400 hover:bg-zinc-800 disabled:opacity-40"
              >
                Edit
              </button>
              {confirmRemove === p.id ? (
                <button
                  onClick={() => remove(p)}
                  disabled={busy}
                  className="rounded bg-red-700 px-2 py-0.5 text-white hover:bg-red-600 disabled:opacity-40"
                >
                  Remove?
                </button>
              ) : (
                <button
                  onClick={() => setConfirmRemove(p.id)}
                  disabled={busy}
                  className="rounded px-2 py-0.5 text-zinc-400 hover:bg-zinc-800 disabled:opacity-40"
                >
                  Remove
                </button>
              )}
            </li>
          ))}
        </ul>
      )}

      {draft ? (
        <form
          className="space-y-2 rounded border border-zinc-800 p-3"
          onSubmit={(e) => {
            e.preventDefault();
            if (!busy) save();
          }}
        >
          <input
            value={draft.name}
            onChange={(e) => setDraft({ ...draft, name: e.target.value })}
            placeholder="Name, e.g. My provider"
            maxLength={40}
            className={inputClass}
            autoFocus
          />
          <input
            value={draft.baseUrl}
            onChange={(e) => setDraft({ ...draft, baseUrl: e.target.value })}
            placeholder="Base address, e.g. https://api.example.com/v1"
            className={`${inputClass} font-mono`}
          />
          <input
            type="password"
            value={draft.key}
            onChange={(e) => setDraft({ ...draft, key: e.target.value, clearKey: false })}
            placeholder={draft.id ? "API key: leave empty to keep the saved one" : "API key (optional for local servers)"}
            className={`${inputClass} font-mono`}
          />
          {draft.id && list.find((p) => p.id === draft.id)?.has_key && (
            <label className="flex items-center gap-2 text-[11px] text-zinc-500">
              <input
                type="checkbox"
                checked={draft.clearKey}
                onChange={(e) => setDraft({ ...draft, clearKey: e.target.checked, key: "" })}
              />
              Remove the saved key
            </label>
          )}
          <div className="flex justify-end gap-2 pt-1">
            <button
              type="button"
              onClick={() => setDraft(null)}
              disabled={busy}
              className="rounded px-3 py-1 text-xs text-zinc-400 hover:bg-zinc-800"
            >
              Cancel
            </button>
            <button
              type="submit"
              disabled={busy || !draft.name.trim() || !draft.baseUrl.trim()}
              className="rounded bg-sky-600 px-3 py-1 text-xs font-medium text-white hover:bg-sky-500 disabled:opacity-40"
            >
              {busy ? "Checking…" : draft.id ? "Save" : "Add provider"}
            </button>
          </div>
        </form>
      ) : (
        list.length < MAX_CUSTOM && (
          <button
            onClick={() => {
              setDraft(EMPTY);
              setMessage(null);
            }}
            className="rounded border border-zinc-700 px-3 py-1 text-xs text-zinc-300 hover:bg-zinc-800"
          >
            + Add custom provider
          </button>
        )
      )}

      {message && (
        <div
          className={`mt-3 rounded px-3 py-2 text-xs [overflow-wrap:anywhere] ${
            message.error ? "bg-red-950/50 text-red-300" : "bg-emerald-950/40 text-emerald-300"
          }`}
        >
          {message.text}
        </div>
      )}
    </div>
  );
}
