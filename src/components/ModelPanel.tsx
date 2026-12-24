import { useEffect, useState } from "react";
import { CollapseButton } from "./SidebarRail";
import { api, PAID_PROVIDERS, PROVIDER_LABELS, type ModelPrefs, type ModelStatus, type ProviderId } from "../lib/api";

interface Props {
  models: ModelStatus[];
  refreshing: boolean;
  onRefresh: () => void;
  /** Saves the user's choices; the list comes back in the new order. */
  onPrefs: (prefs: ModelPrefs) => Promise<void>;
  /** Names of custom providers, shown instead of "Custom 1". */
  labels?: Partial<Record<ProviderId, string>>;
  onCollapse: () => void;
}

const STATE_STYLE: Record<ModelStatus["state"], { dot: string; label: string }> = {
  ready: { dot: "bg-emerald-500", label: "Ready" },
  cooling: { dot: "bg-amber-500", label: "Limit hit" },
  no_key: { dot: "bg-zinc-600", label: "No key" },
  auth_failed: { dot: "bg-red-500", label: "Key rejected" },
  disabled: { dot: "bg-zinc-700", label: "Off" },
};

const NO_PREFS: ModelPrefs = { order: [], disabled: [], pinned: null, provider_order: [], disabled_providers: [] };
const OPEN_KEY = "models.openProviders";

const isCustomized = (p: ModelPrefs) =>
  p.order.length > 0 ||
  p.disabled.length > 0 ||
  p.pinned !== null ||
  p.provider_order.length > 0 ||
  p.disabled_providers.length > 0;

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

/** Providers in the order the agent tries them. A pinned model is tried
 *  first, but it doesn't move its whole provider to the top. */
function providerOrder(models: ModelStatus[]): ProviderId[] {
  const order: ProviderId[] = [];
  for (const m of [...models.filter((m) => !m.pinned), ...models.filter((m) => m.pinned)]) {
    if (!order.includes(m.provider)) order.push(m.provider);
  }
  return order;
}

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
      onClick={(e) => {
        e.stopPropagation();
        onClick();
      }}
      disabled={disabled}
      title={title}
      className="rounded px-1.5 py-0.5 text-[11px] text-zinc-400 hover:bg-zinc-800 hover:text-zinc-100 disabled:opacity-30 disabled:hover:bg-transparent"
    >
      {children}
    </button>
  );
}

export function ModelPanel({ models, refreshing, onRefresh, onPrefs, labels = {}, onCollapse }: Props) {
  const now = useNow();
  const [prefs, setPrefs] = useState<ModelPrefs>(NO_PREFS);
  const [saving, setSaving] = useState(false);
  const [open, setOpen] = useState<ProviderId[] | null>(() => {
    const saved = localStorage.getItem(OPEN_KEY);
    return saved ? (JSON.parse(saved) as ProviderId[]) : null;
  });

  useEffect(() => {
    api.getModelPrefs().then(setPrefs).catch(console.error);
  }, []);

  const providers = providerOrder(models);
  const activeProvider = models.find((m) => m.active)?.provider;
  // Until the user opens or closes a group, show the one in use (or the first).
  const isOpen = (p: ProviderId) => (open ? open.includes(p) : p === (activeProvider ?? providers[0]));

  const toggleOpen = (p: ProviderId) => {
    const current = providers.filter(isOpen);
    const next = current.includes(p) ? current.filter((q) => q !== p) : [...current, p];
    localStorage.setItem(OPEN_KEY, JSON.stringify(next));
    setOpen(next);
  };

  const save = async (next: ModelPrefs) => {
    if (saving) return;
    setSaving(true);
    try {
      await onPrefs(next);
      setPrefs(next);
    } finally {
      setSaving(false);
    }
  };

  const keys = () => models.map((m) => m.key);

  /** Moves a model up or down among its own provider's models. */
  const moveModel = (m: ModelStatus, by: -1 | 1) => {
    const order = keys();
    const same = models.filter((x) => x.provider === m.provider && !x.pinned).map((x) => x.key);
    const neighbor = same[same.indexOf(m.key) + by];
    if (!neighbor) return;
    const a = order.indexOf(m.key);
    const b = order.indexOf(neighbor);
    [order[a], order[b]] = [order[b], order[a]];
    save({ ...prefs, order });
  };

  const moveProvider = (p: ProviderId, by: -1 | 1) => {
    const order = [...providers];
    const i = order.indexOf(p);
    const j = i + by;
    if (j < 0 || j >= order.length) return;
    [order[i], order[j]] = [order[j], order[i]];
    save({ ...prefs, order: keys(), provider_order: order });
  };

  const toggleProvider = (p: ProviderId) => {
    const off = prefs.disabled_providers.includes(p);
    save({
      ...prefs,
      disabled_providers: off ? prefs.disabled_providers.filter((q) => q !== p) : [...prefs.disabled_providers, p],
    });
  };

  const toggleModel = (m: ModelStatus) => {
    save({
      ...prefs,
      disabled: m.disabled ? prefs.disabled.filter((k) => k !== m.key) : [...prefs.disabled, m.key],
      pinned: !m.disabled && m.pinned ? null : prefs.pinned,
    });
  };

  const togglePin = (m: ModelStatus) => save({ ...prefs, pinned: m.pinned ? null : m.key });

  const usable = models.filter((m) => m.state !== "disabled");
  const ready = usable.filter((m) => m.state === "ready").length;
  const totalRequests = models.reduce((sum, m) => sum + m.requests_today, 0);
  const totalTokens = models.reduce((sum, m) => sum + m.prompt_tokens_today + m.completion_tokens_today, 0);

  return (
    <aside className="flex w-80 shrink-0 flex-col border-l border-zinc-800 bg-zinc-950">
      <div className="flex items-center justify-between border-b border-zinc-800 px-4 py-3">
        <div className="min-w-0">
          <div className="text-sm font-medium text-zinc-200">Models</div>
          <div className="text-xs text-zinc-500">
            {ready}/{usable.length} ready · today {totalRequests} req · {formatTokens(totalTokens)} tokens
          </div>
        </div>
        <div className="flex shrink-0 items-center gap-1">
          {isCustomized(prefs) && (
            <button
              onClick={() => save(NO_PREFS)}
              disabled={saving}
              className="rounded px-2 py-1 text-xs text-zinc-500 hover:bg-zinc-800 hover:text-zinc-300 disabled:opacity-50"
              title="Back to the default order, with every provider and model on and nothing pinned"
            >
              Reset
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
          <CollapseButton side="right" onClick={onCollapse} />
        </div>
      </div>

      <div className="flex-1 overflow-y-auto overflow-x-hidden">
        {models.length === 0 && (
          <div className="p-4 text-xs leading-5 text-zinc-500">
            No models yet. Add a Groq or OpenRouter key in Settings; their free models will appear here.
          </div>
        )}
        {providers.map((p, pi) => {
          const group = models.filter((m) => m.provider === p);
          const providerOff = prefs.disabled_providers.includes(p);
          const groupReady = group.filter((m) => m.state === "ready").length;
          const expanded = isOpen(p);
          const inUse = group.some((m) => m.active);
          return (
            <div key={p} className="border-b border-zinc-800">
              <div
                className={`group flex cursor-pointer items-center gap-2 px-3 py-2 hover:bg-zinc-900 ${
                  inUse ? "bg-sky-950/20" : ""
                }`}
                onClick={() => toggleOpen(p)}
              >
                <input
                  type="checkbox"
                  checked={!providerOff}
                  disabled={saving}
                  onClick={(e) => e.stopPropagation()}
                  onChange={() => toggleProvider(p)}
                  title={providerOff ? "Let the agent use this provider" : "Never use this provider's models"}
                />
                <span className={`text-xs font-medium ${providerOff ? "text-zinc-500" : "text-zinc-200"}`}>
                  {labels[p] ?? PROVIDER_LABELS[p]}
                </span>
                {PAID_PROVIDERS.includes(p) && (
                  <span
                    className="shrink-0 rounded bg-amber-900/60 px-1 text-[10px] text-amber-300"
                    title="These requests cost money on your account"
                  >
                    paid
                  </span>
                )}
                <span className="truncate text-[11px] text-zinc-500">
                  {providerOff ? "off" : `${group.length} models · ${groupReady} ready`}
                </span>
                <span className="ml-auto flex shrink-0 items-center">
                  <span className="hidden group-hover:flex">
                    <RowButton onClick={() => moveProvider(p, -1)} disabled={saving || pi === 0} title="Try this provider earlier">
                      ↑
                    </RowButton>
                    <RowButton
                      onClick={() => moveProvider(p, 1)}
                      disabled={saving || pi === providers.length - 1}
                      title="Try this provider later"
                    >
                      ↓
                    </RowButton>
                  </span>
                  <span className="w-4 text-center text-[10px] text-zinc-500">{expanded ? "▼" : "▶"}</span>
                </span>
              </div>

              {expanded &&
                group.map((m, i) => {
                  const style = STATE_STYLE[m.state];
                  return (
                    <div
                      key={m.key}
                      className={`group border-t border-zinc-900 py-2 pl-7 pr-3 ${m.active ? "bg-sky-950/30" : ""} ${
                        m.state === "disabled" ? "opacity-50" : ""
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
                          <span
                            className="shrink-0 rounded bg-sky-900/60 px-1 text-[10px] text-sky-300"
                            title="Always tried first"
                          >
                            pinned
                          </span>
                        )}
                        {m.active && <span className="ml-auto shrink-0 text-[10px] text-sky-400">in use</span>}
                      </div>
                      <div className="mt-1 pl-6 text-[11px] leading-4 text-zinc-500">
                        <div>
                          {formatTokens(m.context_window)} context ·{" "}
                          {m.state === "cooling" && m.cooldown_until ? (
                            <span className="text-amber-400">back in {formatWait(m.cooldown_until - now)}</span>
                          ) : (
                            <span>{style.label}</span>
                          )}
                          {m.requests_today > 0 && ` · ${m.requests_today} req today`}
                          {m.failures_today > 0 && ` · ${m.failures_today} failed`}
                          {m.remaining_requests !== null && ` · ${m.remaining_requests} left`}
                        </div>
                      </div>
                      <div className="mt-1 hidden items-center gap-0.5 pl-5 group-hover:flex">
                        <RowButton
                          onClick={() => moveModel(m, -1)}
                          disabled={saving || m.pinned || i === 0}
                          title="Try this model earlier"
                        >
                          ↑
                        </RowButton>
                        <RowButton
                          onClick={() => moveModel(m, 1)}
                          disabled={saving || m.pinned || i === group.length - 1}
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
                          onClick={() => toggleModel(m)}
                          disabled={saving}
                          title={m.disabled ? "Let the agent use this model again" : "Never use this model"}
                        >
                          {m.disabled ? "Turn on" : "Turn off"}
                        </RowButton>
                      </div>
                    </div>
                  );
                })}
            </div>
          );
        })}
      </div>
      <div className="border-t border-zinc-800 px-4 py-2 text-[11px] leading-4 text-zinc-600">
        The agent tries providers top to bottom and switches when a model hits its limit. Tick a provider to use it;
        open it to reorder, pin or turn off single models.
      </div>
    </aside>
  );
}
