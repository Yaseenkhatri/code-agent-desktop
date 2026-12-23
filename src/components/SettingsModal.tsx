import { useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { CustomProviders } from "./CustomProviders";
import { api, PROVIDER_KEY_URLS, PROVIDER_LABELS, type ProviderId, type Settings } from "../lib/api";

interface Props {
  settings: Settings;
  onClose: () => void;
  onChanged: () => void;
}

/** Free tiers worth suggesting when the user has no key yet. */
const FREE_KEY_SOURCES: ProviderId[] = ["groq", "openrouter"];

export function SettingsModal({ settings, onClose, onChanged }: Props) {
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ text: string; error: boolean } | null>(null);

  const saved = settings.providers.filter((p) => p.needs_key && p.has_key);

  const describe = (chainLength: number, errors: string[]) =>
    errors.length ? ` Some providers could not be reached: ${errors.join("; ")}` : ` ${chainLength} free models available.`;

  const add = async () => {
    setBusy(true);
    setMessage(null);
    try {
      const r = await api.addApiKey(draft);
      setDraft("");
      const label = PROVIDER_LABELS[r.provider];
      const what = r.replaced ? `Replaced your ${label} key.` : `Added a ${label} key.`;
      const paid =
        r.provider === "openai" && !settings.allow_paid_models
          ? " OpenAI is paid: it is used only if you allow paid models below."
          : "";
      setMessage({ text: what + paid + describe(r.refresh.chain.length, r.refresh.errors), error: r.refresh.errors.length > 0 });
      onChanged();
      // Close once the confirmation has been read; errors stay open.
      if (!r.refresh.errors.length) setTimeout(onClose, 1500);
    } catch (e) {
      setMessage({ text: String(e), error: true });
    } finally {
      setBusy(false);
    }
  };

  const remove = async (provider: ProviderId) => {
    setBusy(true);
    setMessage(null);
    try {
      const r = await api.removeApiKey(provider);
      setMessage({ text: `Removed your ${PROVIDER_LABELS[provider]} key.` + describe(r.chain.length, r.errors), error: false });
      onChanged();
    } catch (e) {
      setMessage({ text: String(e), error: true });
    } finally {
      setBusy(false);
    }
  };

  const togglePaid = async (enabled: boolean) => {
    setBusy(true);
    setMessage(null);
    try {
      const r = await api.setAllowPaidModels(enabled);
      const paidCount = r.chain.filter((m) => m.provider === "openai").length;
      setMessage({
        text: enabled
          ? paidCount
            ? `Paid models allowed: ${paidCount} OpenAI models added after the free ones.`
            : "Paid models allowed. Add an OpenAI key to use them."
          : "Paid models turned off. Only free models will be used.",
        error: r.errors.length > 0,
      });
      onChanged();
    } catch (e) {
      setMessage({ text: String(e), error: true });
    } finally {
      setBusy(false);
    }
  };

  const toggleAutoApprove = async (enabled: boolean) => {
    await api.setAutoApproveEdits(enabled);
    onChanged();
  };

  return (
    <div className="fixed inset-0 z-10 flex items-center justify-center bg-black/60" onClick={onClose}>
      <div
        className="max-h-[90vh] w-[520px] max-w-[95vw] overflow-y-auto rounded-xl border border-zinc-800 bg-zinc-900 p-5 shadow-2xl"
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
          Paste any supported key: the app detects which provider it belongs to. Keys are stored in your OS
          keychain. Adding more than one lets the agent switch when one hits its limit.
        </p>

        <form
          className="flex gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            if (draft.trim() && !busy) add();
          }}
        >
          <input
            type="password"
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            placeholder="Paste an API key"
            className="flex-1 rounded border border-zinc-700 bg-zinc-950 px-2 py-1.5 font-mono text-xs text-zinc-100 outline-none focus:border-sky-600"
          />
          <button
            type="submit"
            disabled={busy || !draft.trim()}
            className="rounded bg-sky-600 px-3 text-xs font-medium text-white hover:bg-sky-500 disabled:opacity-40"
          >
            {busy ? "Checking…" : "Add key"}
          </button>
        </form>

        {saved.length > 0 && (
          <ul className="mt-3 divide-y divide-zinc-800 rounded border border-zinc-800">
            {saved.map((p, i) => (
              <li key={p.id} className="flex items-center justify-between px-3 py-2 text-xs">
                <span className="text-zinc-300">
                  Key {i + 1} · {PROVIDER_LABELS[p.id]}
                  {p.free ? (
                    <span className="ml-2 text-emerald-400">free tier</span>
                  ) : (
                    <span className="ml-2 text-amber-400">
                      paid · {settings.allow_paid_models ? "allowed" : "not used"}
                    </span>
                  )}
                </span>
                <button
                  onClick={() => remove(p.id)}
                  disabled={busy}
                  className="rounded px-2 py-0.5 text-zinc-400 hover:bg-zinc-800 disabled:opacity-40"
                >
                  Remove
                </button>
              </li>
            ))}
          </ul>
        )}

        <p className="mt-3 text-xs text-zinc-500">
          No key yet? Get a free one:{" "}
          {FREE_KEY_SOURCES.map((id, i) => (
            <span key={id}>
              {i > 0 && " or "}
              <button onClick={() => openUrl(PROVIDER_KEY_URLS[id]!)} className="text-sky-400 hover:underline">
                {PROVIDER_LABELS[id]}
              </button>
            </span>
          ))}
          . Ollama needs no key: if it is running locally, its models are added automatically.
        </p>

        {message && (
          <div
            className={`mt-3 rounded px-3 py-2 text-xs ${message.error ? "bg-red-950/50 text-red-300" : "bg-emerald-950/40 text-emerald-300"}`}
          >
            {message.text}
          </div>
        )}

        <CustomProviders onChanged={onChanged} />

        <h3 className="mb-2 mt-5 text-sm font-medium text-zinc-300">Paid models</h3>
        <label className="flex cursor-pointer items-start gap-2 text-xs text-zinc-400">
          <input
            type="checkbox"
            checked={settings.allow_paid_models}
            disabled={busy}
            onChange={(e) => togglePaid(e.target.checked)}
            className="mt-0.5"
          />
          <span>
            Allow paid models (OpenAI). <span className="text-amber-400">Requests cost money on your OpenAI account.</span>{" "}
            They are tried only after every free model, unless you move OpenAI up in the model panel. Set a spending
            limit on your OpenAI account to be safe.
          </span>
        </label>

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
