// Typed wrappers around the Rust commands in src-tauri/src/{agent,commands}.rs.
import { invoke } from "@tauri-apps/api/core";

export type ProviderId = "groq" | "openrouter" | "openai" | "ollama" | "custom1" | "custom2" | "custom3";

export interface ProviderInfo {
  id: ProviderId;
  needs_key: boolean;
  has_key: boolean;
  free: boolean;
}

export interface Settings {
  providers: ProviderInfo[];
  /** Paid providers (OpenAI) are listed and used only when this is on. */
  allow_paid_models: boolean;
  auto_approve_edits: boolean;
}

export interface ModelCandidate {
  provider: ProviderId;
  model: string;
  context_window: number;
  supports_tools: boolean;
}

export interface RefreshResult {
  chain: ModelCandidate[];
  errors: string[];
}

export interface AddKeyResult {
  provider: ProviderId;
  replaced: boolean;
  refresh: RefreshResult;
}

export type ModelState = "ready" | "cooling" | "no_key" | "auth_failed" | "disabled";

export interface ModelStatus {
  key: string;
  provider: ProviderId;
  model: string;
  context_window: number;
  /** False: the model runs tools in text mode. */
  supports_tools: boolean;
  state: ModelState;
  /** Turned off by the user: never picked. */
  disabled: boolean;
  /** Pinned by the user: always tried first. */
  pinned: boolean;
  /** The whole provider is turned off. */
  provider_disabled: boolean;
  cooldown_until: number | null;
  reason: string | null;
  active: boolean;
  requests_today: number;
  prompt_tokens_today: number;
  completion_tokens_today: number;
  failures_today: number;
  remaining_requests: number | null;
  remaining_tokens: number | null;
}

/** The user's model chain choices; keys are "provider/model". */
export interface ModelPrefs {
  order: string[];
  disabled: string[];
  pinned: string | null;
  /** Preferred provider order; unlisted providers follow in the default order. */
  provider_order: ProviderId[];
  /** Providers turned off as a whole. */
  disabled_providers: ProviderId[];
}

export interface ApprovalRequest {
  approval_id: string;
  kind: "edit" | "command";
  title: string;
  detail: string;
}

export interface SessionSummary {
  id: string;
  /** First 60 characters of the first prompt. */
  title: string;
  workspace_dir: string;
  created_at: number;
  /** Time of the newest message (ms). */
  updated_at: number;
  message_count: number;
}

export type HistoryItem =
  | { kind: "user"; text: string }
  | { kind: "assistant"; text: string }
  | { kind: "tool"; name: string; summary: string; ok: boolean };

export interface OpenedSession {
  id: string;
  workspace_dir: string;
  items: HistoryItem[];
}

/** A user-added OpenAI-compatible provider. */
export interface CustomProviderInfo {
  id: ProviderId;
  name: string;
  base_url: string;
  has_key: boolean;
}

export interface SaveCustomResult {
  id: ProviderId;
  /** Chat models the provider lists. */
  models: number;
  refresh: RefreshResult;
}

export interface RestoreReport {
  restored: string[];
  deleted: string[];
}

export const api = {
  runAgentTurn: (prompt: string, workspaceDir: string) =>
    invoke<string>("run_agent_turn", { prompt, workspaceDir }),
  resolveApproval: (approvalId: string, approved: boolean) =>
    invoke<void>("resolve_tool_approval", { approvalId, approved }),
  cancel: () => invoke<void>("cancel_agent_turn"),
  newSession: () => invoke<void>("new_session"),
  undo: () => invoke<RestoreReport>("undo_last_change"),
  setAutoApproveEdits: (enabled: boolean) => invoke<void>("set_auto_approve_edits", { enabled }),
  setAllowPaidModels: (enabled: boolean) => invoke<RefreshResult>("set_allow_paid_models", { enabled }),
  listCustomProviders: () => invoke<CustomProviderInfo[]>("list_custom_providers"),
  /** `id` omitted adds a provider; `key` omitted keeps the saved key, "" removes it. */
  saveCustomProvider: (p: { id?: ProviderId; name: string; baseUrl: string; key?: string }) =>
    invoke<SaveCustomResult>("save_custom_provider", {
      id: p.id ?? null,
      name: p.name,
      baseUrl: p.baseUrl,
      key: p.key ?? null,
    }),
  removeCustomProvider: (id: ProviderId) => invoke<RefreshResult>("remove_custom_provider", { id }),
  getSettings: () => invoke<Settings>("get_settings"),
  addApiKey: (key: string) => invoke<AddKeyResult>("add_api_key", { key }),
  removeApiKey: (provider: ProviderId) => invoke<RefreshResult>("remove_api_key", { provider }),
  refreshModels: () => invoke<RefreshResult>("refresh_models"),
  getModelStatus: () => invoke<ModelStatus[]>("get_model_status"),
  getModelPrefs: () => invoke<ModelPrefs>("get_model_prefs"),
  setModelPrefs: (prefs: ModelPrefs) => invoke<ModelStatus[]>("set_model_prefs", { prefs }),
  listSessions: (workspaceDir?: string) =>
    invoke<SessionSummary[]>("list_sessions", { workspaceDir: workspaceDir ?? null }),
  openSession: (sessionId: string) => invoke<OpenedSession>("open_session", { sessionId }),
  deleteSession: (sessionId: string) => invoke<void>("delete_session", { sessionId }),
};

/** Providers that cost money; used only when paid models are allowed. */
export const PAID_PROVIDERS: ProviderId[] = ["openai"];

export const PROVIDER_LABELS: Record<ProviderId, string> = {
  groq: "Groq",
  openrouter: "OpenRouter",
  openai: "OpenAI",
  ollama: "Ollama (local)",
  custom1: "Custom 1",
  custom2: "Custom 2",
  custom3: "Custom 3",
};

export const PROVIDER_KEY_URLS: Partial<Record<ProviderId, string>> = {
  groq: "https://console.groq.com/keys",
  openrouter: "https://openrouter.ai/keys",
  openai: "https://platform.openai.com/api-keys",
};
