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
      <span className="rounded bg-zinc-800 px-1 py-0.5 text-base leading-none text-zinc-200">{side === "left" ? "»" : "«"}</span>
      <span className="text-xs font-medium tracking-wide [writing-mode:vertical-rl]">{label}</span>
      {hint && <span className="text-[10px] text-zinc-600 [writing-mode:vertical-rl]">{hint}</span>}
    </button>
  );
}

/** Full-width bar at the bottom of a side panel that collapses it. */
export function CollapseButton({ side, onClick }: { side: "left" | "right"; onClick: () => void }) {
  return (
    <button
      onClick={onClick}
      title="Collapse panel"
      className={`flex w-full shrink-0 items-center gap-2 border-t border-zinc-800 bg-zinc-900 px-3 py-2 text-xs font-medium text-zinc-300 hover:bg-zinc-800 hover:text-white ${
        side === "left" ? "justify-start" : "justify-end"
      }`}
    >
      {side === "left" ? (
        <>
          <span className="text-base leading-none">«</span> Collapse
        </>
      ) : (
        <>
          Collapse <span className="text-base leading-none">»</span>
        </>
      )}
    </button>
  );
}
