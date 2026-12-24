import { useCallback, useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { ChatView } from "./components/ChatView";
import { HistoryPanel } from "./components/HistoryPanel";
import { ModelPanel } from "./components/ModelPanel";
import { SettingsModal } from "./components/SettingsModal";
import { SidebarRail } from "./components/SidebarRail";
import { useAgent } from "./hooks/useAgent";
import { api, type ModelPrefs, type ModelStatus, type ProviderId, type Settings } from "./lib/api";

const WORKSPACE_KEY = "workspace";
const SHOW_HISTORY_KEY = "history.visible";
const SHOW_MODELS_KEY = "models.visible";

function App() {
  const [workspace, setWorkspace] = useState<string | null>(() => localStorage.getItem(WORKSPACE_KEY));
  const [settings, setSettings] = useState<Settings | null>(null);
  const [models, setModels] = useState<ModelStatus[]>([]);
  const [showSettings, setShowSettings] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const [showHistory, setShowHistory] = useState(() => localStorage.getItem(SHOW_HISTORY_KEY) !== "0");
  const [showModels, setShowModels] = useState(() => localStorage.getItem(SHOW_MODELS_KEY) !== "0");
  const agent = useAgent(workspace);

  const [customNames, setCustomNames] = useState<Partial<Record<ProviderId, string>>>({});
  const loadSettings = useCallback(() => {
    api.getSettings().then(setSettings).catch(console.error);
    api
      .listCustomProviders()
      .then((list) => setCustomNames(Object.fromEntries(list.map((p) => [p.id, p.name]))))
      .catch(console.error);
  }, []);
  const loadModels = useCallback(() => api.getModelStatus().then(setModels).catch(console.error), []);

  useEffect(() => {
    loadSettings();
    loadModels();
    const unlisten = listen("usage:updated", () => loadModels());
    // Cooldowns expire on their own; poll so the panel catches up.
    const id = setInterval(loadModels, 15_000);
    return () => {
      unlisten.then((u) => u());
      clearInterval(id);
    };
  }, [loadSettings, loadModels]);

  const pickWorkspace = async () => {
    const dir = await open({ directory: true, multiple: false, title: "Open project folder" });
    if (typeof dir === "string" && dir !== workspace) {
      localStorage.setItem(WORKSPACE_KEY, dir);
      setWorkspace(dir);
      await agent.newChat();
    }
  };

  const toggleHistory = () => {
    localStorage.setItem(SHOW_HISTORY_KEY, showHistory ? "0" : "1");
    setShowHistory(!showHistory);
  };

  const toggleModels = () => {
    localStorage.setItem(SHOW_MODELS_KEY, showModels ? "0" : "1");
    setShowModels(!showModels);
  };

  /** Reopens a past chat; its project folder becomes the open folder. */
  const openChat = async (id: string) => {
    const dir = await agent.openChat(id);
    if (dir && dir !== workspace) {
      localStorage.setItem(WORKSPACE_KEY, dir);
      setWorkspace(dir);
    }
  };

  const savePrefs = async (prefs: ModelPrefs) => {
    try {
      setModels(await api.setModelPrefs(prefs));
    } catch (e) {
      console.error(e);
    }
  };

  const refresh = async () => {
    setRefreshing(true);
    try {
      await api.refreshModels();
    } catch (e) {
      console.error(e);
    } finally {
      await loadModels();
      setRefreshing(false);
    }
  };

  const hasKey = settings?.providers.some((p) => p.has_key) ?? false;
  const placeholder = !workspace
    ? "Open a project folder first"
    : models.length === 0
      ? "Add an API key in Settings first"
      : "Ask the agent… e.g. “Add input validation to the signup form”";

  return (
    <div className="flex h-screen flex-col overflow-hidden bg-zinc-900 text-zinc-100">
      <header className="flex items-center gap-3 border-b border-zinc-800 px-4 py-2">
        <button
          onClick={toggleHistory}
          className={`rounded px-2 py-1 text-xs hover:bg-zinc-800 ${showHistory ? "text-zinc-100" : "text-zinc-400"}`}
          title={showHistory ? "Hide past chats" : "Show past chats"}
        >
          ☰ History
        </button>
        <span className="text-sm font-semibold">Code Agent</span>
        <button
          onClick={pickWorkspace}
          className="max-w-md truncate rounded border border-zinc-700 px-2 py-1 text-left font-mono text-xs text-zinc-300 hover:bg-zinc-800"
          title={workspace ?? undefined}
        >
          {workspace ?? "Open folder…"}
        </button>
        <div className="ml-auto flex min-w-0 items-center gap-2">
          {agent.currentModel && (
            <span className="truncate font-mono text-xs text-zinc-500" title="Model used for the last request">
              {agent.currentModel}
            </span>
          )}
          <button
            onClick={agent.undo}
            disabled={agent.checkpoints === 0 || agent.busy}
            className="rounded px-2 py-1 text-xs text-zinc-300 hover:bg-zinc-800 disabled:opacity-40"
            title="Revert the agent's last change"
          >
            Undo{agent.checkpoints > 0 && ` (${agent.checkpoints})`}
          </button>
          <button
            onClick={agent.newChat}
            disabled={agent.busy}
            className="rounded px-2 py-1 text-xs text-zinc-300 hover:bg-zinc-800 disabled:opacity-40"
          >
            New chat
          </button>
          <button
            onClick={() => setShowSettings(true)}
            className={`rounded px-2 py-1 text-xs hover:bg-zinc-800 ${hasKey ? "text-zinc-300" : "text-amber-400"}`}
          >
            Settings
          </button>
        </div>
      </header>

      <div className="flex min-h-0 flex-1">
        {showHistory ? (
          <HistoryPanel
            workspace={workspace}
            activeId={agent.sessionId}
            version={agent.historyVersion}
            busy={agent.busy}
            onOpen={openChat}
            onDelete={agent.deleteChat}
            onCollapse={toggleHistory}
          />
        ) : (
          <SidebarRail side="left" label="Chats" onExpand={toggleHistory} />
        )}
        <ChatView
          items={agent.items}
          busy={agent.busy}
          status={agent.status}
          disabled={!workspace || models.length === 0}
          placeholder={placeholder}
          onSend={agent.send}
          onCancel={agent.cancel}
          onResolve={agent.resolveApproval}
        />
        {showModels ? (
          <ModelPanel
            models={models}
            refreshing={refreshing}
            onRefresh={refresh}
            onPrefs={savePrefs}
            labels={customNames}
            onCollapse={toggleModels}
          />
        ) : (
          <SidebarRail
            side="right"
            label="Models"
            hint={`${models.filter((m) => m.state === "ready").length} ready`}
            onExpand={toggleModels}
          />
        )}
      </div>

      {showSettings && settings && (
        <SettingsModal
          settings={settings}
          onClose={() => setShowSettings(false)}
          onChanged={() => {
            loadSettings();
            loadModels();
          }}
        />
      )}
    </div>
  );
}

export default App;
