import { useEffect, useState } from "react";
import { api, PROVIDER_LABELS, type ModelPrefs, type ModelStatus } from "../lib/api";

interface Props {
  models: ModelStatus[];
  refreshing: boolean;
  onRefresh: () => void;
  /** Saves the user's order, off and pinned choices. */
  onPrefs: (prefs: ModelPrefs) => Promise<void>;
}

/** The choices the list currently shows, as the router stores them. */
function prefsOf(models: ModelStatus[]): ModelPrefs {
  return {
    order: models.map((m) => m.key),
    disabled: models.filter((m) => m.disabled).map((m) => m.key),
    pinned: models.find((m) => m.pinned)?.key ?? null,
  };
}

const NO_PREFS: ModelPrefs = { order: [], disabled: [], pinned: null };

const isCustomized = (p: ModelPrefs) => p.order.length > 0 || p.disabled.length > 0 || p.pinned !== null;

function RowButton({
  onClick,
  disabled,
  title,
  children,
}: {
  onClick: () => void;
  disabled?: boolean;
  title: string;
  children: React.ReactNode;
}) {
  return (
    <button
      onClick={onClick}
      disabled={disabled}
      title={title}
      className="rounded px-1.5 py-0.5 text-[11px] text-zinc-400 hover:bg-zinc-800 hover:text-zinc-100 disabled:opacity-30 disabled:hover:bg-transparent"
    >
      {children}
    </button>
  );
}

const STATE_STYLE: Record<ModelStatus["state"], { dot: string; label: string }> = {
  ready: { dot: "bg-emerald-500", label: "Ready" },
  cooling: { dot: "bg-amber-500", label: "Limit hit" },
  no_key: { dot: "bg-zinc-600", label: "No key" },
  auth_failed: { dot: "bg-red-500", label: "Key rejected" },
  disabled: { dot: "bg-zinc-700", label: "Off" },
};

function formatTokens(n: number): string {
  return n >= 1_000_000 ? `${(n / 1_000_000).toFixed(1)}M` : n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n);
}

function formatWait(ms: number): string {
  const s = Math.max(0, Math.ceil(ms / 1000));
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.ceil(s / 60)}m`;
  return `${Math.floor(s / 3600)}h ${Math.ceil((s % 3600) / 60)}m`;
}

/** Re-renders every second so cooldown countdowns stay current. */
function useNow(): number {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const id = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(id);
  }, []);
  return now;
}

export function ModelPanel({ models, refreshing, onRefresh, onPrefs }: Props) {
  const now = useNow();
  const [saving, setSaving] = useState(false);
  const [customized, setCustomized] = useState(false);
  useEffect(() => {
    api
      .getModelPrefs()
      .then((p) => setCustomized(isCustomized(p)))
      .catch(console.error);
  }, []);

  const save = async (prefs: ModelPrefs) => {
    if (saving) return;
    setSaving(true);
    try {
      await onPrefs(prefs);
      setCustomized(isCustomized(prefs));
    } finally {
      setSaving(false);
    }
  };

  const move = (index: number, by: -1 | 1) => {
    const keys = models.map((m) => m.key);
    const target = index + by;
    if (target < 0 || target >= keys.length) return;
    [keys[index], keys[target]] = [keys[target], keys[index]];
    save({ ...prefsOf(models), order: keys });
  };

  const toggleOff = (m: ModelStatus) => {
    const p = prefsOf(models);
    save({
      ...p,
      disabled: m.disabled ? p.disabled.filter((k) => k !== m.key) : [...p.disabled, m.key],
      pinned: !m.disabled && m.pinned ? null : p.pinned,
    });
  };

  const togglePin = (m: ModelStatus) => save({ ...prefsOf(models), pinned: m.pinned ? null : m.key });
  const totalRequests = models.reduce((sum, m) => sum + m.requests_today, 0);
  const totalTokens = models.reduce((sum, m) => sum + m.prompt_tokens_today + m.completion_tokens_today, 0);
  const ready = models.filter((m) => m.state === "ready").length;

  return (
    <aside className="flex w-80 shrink-0 flex-col border-l border-zinc-800 bg-zinc-950">
      <div className="flex items-center justify-between border-b border-zinc-800 px-4 py-3">
        <div>
          <div className="text-sm font-medium text-zinc-200">Free models</div>
          <div className="text-xs text-zinc-500">
            {ready}/{models.length} ready · today {totalRequests} req · {formatTokens(totalTokens)} tokens
          </div>
        </div>
        <div className="flex shrink-0 items-center gap-1">
          {customized && (
            <button
              onClick={() => save(NO_PREFS)}
              disabled={saving}
              className="rounded px-2 py-1 text-xs text-zinc-500 hover:bg-zinc-800 hover:text-zinc-300 disabled:opacity-50"
              title="Back to the default order, with every model on and nothing pinned"
            >
              Reset order
            </button>
          )}
          <button
            onClick={onRefresh}
            disabled={refreshing}
            className="rounded px-2 py-1 text-xs text-zinc-400 hover:bg-zinc-800 disabled:opacity-50"
            title="Fetch the current list of free models from each provider"
          >
            {refreshing ? "…" : "Refresh"}
          </button>
        </div>
      </div>

      <div className="flex-1 overflow-y-auto">
        {models.length === 0 && (
          <div className="p-4 text-xs leading-5 text-zinc-500">
            No models yet. Add a Groq or OpenRouter key in Settings; their free models will appear here.
          </div>
        )}
        {models.map((m, i) => {
          const style = STATE_STYLE[m.state];
          return (
            <div
              key={m.key}
              className={`group border-b border-zinc-900 px-4 py-2.5 ${m.active ? "bg-sky-950/30" : ""} ${
                m.disabled ? "opacity-50" : ""
              }`}
              title={m.reason ?? undefined}
            >
              <div className="flex items-center gap-2">
                <span className="w-4 text-right text-[10px] text-zinc-600">{i + 1}</span>
                <span className={`h-2 w-2 shrink-0 rounded-full ${style.dot}`} />
                <span className="truncate font-mono text-xs text-zinc-200">{m.model}</span>
                {!m.supports_tools && (
                  <span
                    className="shrink-0 rounded bg-zinc-800 px-1 text-[10px] text-zinc-400"
                    title="No native tool support: tools run through text. Works, but less reliably."
                  >
                    text mode
                  </span>
                )}
                {m.pinned && (
                  <span className="shrink-0 rounded bg-sky-900/60 px-1 text-[10px] text-sky-300" title="Always tried first">
                    pinned
                  </span>
                )}
                {m.active && <span className="ml-auto shrink-0 text-[10px] text-sky-400">in use</span>}
              </div>
              <div className="mt-1 hidden items-center gap-0.5 pl-7 group-hover:flex">
                <RowButton onClick={() => move(i, -1)} disabled={saving || i === 0 || m.pinned} title="Try this model earlier">
                  ↑
                </RowButton>
                <RowButton
                  onClick={() => move(i, 1)}
                  disabled={saving || i === models.length - 1 || m.pinned}
                  title="Try this model later"
                >
                  ↓
                </RowButton>
                <RowButton
                  onClick={() => togglePin(m)}
                  disabled={saving}
                  title={m.pinned ? "Stop trying this model first" : "Always try this model first (also turns it on)"}
                >
                  {m.pinned ? "Unpin" : "Pin"}
                </RowButton>
                <RowButton
                  onClick={() => toggleOff(m)}
                  disabled={saving}
                  title={m.disabled ? "Let the agent use this model again" : "Never use this model"}
                >
                  {m.disabled ? "Turn on" : "Turn off"}
                </RowButton>
              </div>
              <div className="mt-1 pl-8 text-[11px] leading-4 text-zinc-500">
                <div>
                  {PROVIDER_LABELS[m.provider]} · {formatTokens(m.context_window)} context ·{" "}
                  {m.state === "cooling" && m.cooldown_until ? (
                    <span className="text-amber-400">back in {formatWait(m.cooldown_until - now)}</span>
                  ) : (
                    <span>{style.label}</span>
                  )}
                </div>
                <div>
                  {m.requests_today} req · {formatTokens(m.prompt_tokens_today + m.completion_tokens_today)} tokens
                  {m.failures_today > 0 && ` · ${m.failures_today} failed`}
                  {m.remaining_requests !== null && ` · ${m.remaining_requests} req left`}
                </div>
              </div>
            </div>
          );
        })}
      </div>
      <div className="border-t border-zinc-800 px-4 py-2 text-[11px] leading-4 text-zinc-600">
        The agent uses the first ready model and switches automatically when one hits its limit. Hover a model to
        reorder, pin or turn it off.
      </div>
    </aside>
  );
}
