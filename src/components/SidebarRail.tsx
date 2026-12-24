interface Props {
  side: "left" | "right";
  label: string;
  /** Short extra text under the label, e.g. "3/12 ready". */
  hint?: string;
  onExpand: () => void;
}

/** The thin strip a collapsed side panel leaves behind; click it to open the panel again. */
export function SidebarRail({ side, label, hint, onExpand }: Props) {
  return (
    <button
      onClick={onExpand}
      title={`Show ${label.toLowerCase()}`}
      className={`flex w-8 shrink-0 flex-col items-center gap-3 bg-zinc-950 py-3 text-zinc-500 hover:bg-zinc-900 hover:text-zinc-200 ${
        side === "left" ? "border-r" : "border-l"
      } border-zinc-800`}
    >
      <span className="text-sm leading-none">{side === "left" ? "»" : "«"}</span>
      <span className="text-xs font-medium tracking-wide [writing-mode:vertical-rl]">{label}</span>
      {hint && <span className="text-[10px] text-zinc-600 [writing-mode:vertical-rl]">{hint}</span>}
    </button>
  );
}

/** The button in a side panel's header that collapses it. */
export function CollapseButton({ side, onClick }: { side: "left" | "right"; onClick: () => void }) {
  return (
    <button
      onClick={onClick}
      title="Collapse panel"
      className="rounded px-1.5 py-0.5 text-sm leading-none text-zinc-500 hover:bg-zinc-800 hover:text-zinc-200"
    >
      {side === "left" ? "«" : "»"}
    </button>
  );
}
