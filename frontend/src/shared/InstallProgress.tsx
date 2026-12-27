// Live checklist for a bot that is being created: the server writes each phase to Redis and the
// caller polls it, so the owner sees real progress instead of a frozen button.
export type InstallStepState = "pending" | "running" | "done" | "failed";

export interface InstallStep {
  key: string;
  label: string;
  state: InstallStepState;
}

export function InstallProgress({
  title,
  steps,
  percent,
  error,
  hint,
}: {
  title: string;
  steps: InstallStep[];
  percent: number;
  error?: string | null;
  hint?: string;
}) {
  const width = Math.min(100, Math.max(0, percent));
  return (
    <div className="rounded-xl border border-[var(--line)] bg-[var(--bg)] p-4" role="status" aria-live="polite">
      <div className="flex items-center justify-between gap-2">
        <h3 className="font-bold">{title}</h3>
        <span className="text-xs text-[var(--hint)]">{width}%</span>
      </div>
      <div
        className="mt-3 h-2 w-full overflow-hidden rounded-full bg-[var(--line)]"
        role="progressbar"
        aria-valuenow={width}
        aria-valuemin={0}
        aria-valuemax={100}
      >
        <div
          className="h-full rounded-full bg-emerald-500 transition-[width] duration-300"
          style={{ width: `${width}%` }}
        />
      </div>
      <ul className="mt-3 space-y-1.5 text-sm">
        {steps.map((step) => (
          <li key={step.key} className="flex items-center justify-between gap-3">
            <span className={step.state === "done" ? "" : "text-[var(--hint)]"}>{step.label}</span>
            <span
              aria-label={step.state}
              className={
                step.state === "done"
                  ? "text-emerald-400"
                  : step.state === "failed"
                    ? "text-red-400"
                    : "text-[var(--hint)]"
              }
            >
              {step.state === "done" ? "✓" : step.state === "running" ? "…" : step.state === "failed" ? "✕" : "•"}
            </span>
          </li>
        ))}
      </ul>
      {error ? (
        <p role="alert" className="mt-3 text-xs text-red-400">
          {error}
        </p>
      ) : hint ? (
        <p className="mt-3 text-xs text-[var(--hint)]">{hint}</p>
      ) : null}
    </div>
  );
}
