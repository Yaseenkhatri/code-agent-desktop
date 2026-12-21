import type { ApprovalRequest } from "../lib/api";

interface Props {
  request: ApprovalRequest;
  status: "pending" | "approved" | "rejected";
  onResolve: (approvalId: string, approved: boolean) => void;
}

function DiffView({ diff }: { diff: string }) {
  return (
    <pre className="max-h-96 overflow-auto bg-zinc-950 p-3 font-mono text-xs leading-5">
      {diff.split("\n").map((line, i) => {
        const color = line.startsWith("+++") || line.startsWith("---")
          ? "text-zinc-500"
          : line.startsWith("+")
            ? "bg-emerald-950/60 text-emerald-300"
            : line.startsWith("-")
              ? "bg-red-950/60 text-red-300"
              : line.startsWith("@@")
                ? "text-sky-400"
                : "text-zinc-300";
        return (
          <div key={i} className={`whitespace-pre ${color}`}>
            {line || " "}
          </div>
        );
      })}
    </pre>
  );
}

export function ApprovalCard({ request, status, onResolve }: Props) {
  const isEdit = request.kind === "edit";
  return (
    <div className="overflow-hidden rounded-lg border border-amber-700/50 bg-zinc-900">
      <div className="flex items-center justify-between gap-3 border-b border-zinc-800 px-3 py-2">
        <div className="min-w-0 text-sm">
          <span className="text-amber-400">{isEdit ? "Edit file" : "Run command"}</span>{" "}
          <code className="[overflow-wrap:anywhere] text-zinc-200">{request.title}</code>
        </div>
        {status === "pending" ? (
          <div className="flex shrink-0 gap-2">
            <button
              onClick={() => onResolve(request.approval_id, false)}
              className="rounded px-3 py-1 text-sm text-zinc-300 hover:bg-zinc-800"
            >
              Reject
            </button>
            <button
              onClick={() => onResolve(request.approval_id, true)}
              className="rounded bg-emerald-600 px-3 py-1 text-sm font-medium text-white hover:bg-emerald-500"
            >
              {isEdit ? "Apply" : "Run"}
            </button>
          </div>
        ) : (
          <span className={`text-xs ${status === "approved" ? "text-emerald-400" : "text-zinc-500"}`}>
            {status === "approved" ? "Approved" : "Rejected"}
          </span>
        )}
      </div>
      {isEdit ? (
        <DiffView diff={request.detail} />
      ) : (
        <pre className="whitespace-pre-wrap [overflow-wrap:anywhere] bg-zinc-950 p-3 font-mono text-xs text-zinc-200">$ {request.detail}</pre>
      )}
    </div>
  );
}
