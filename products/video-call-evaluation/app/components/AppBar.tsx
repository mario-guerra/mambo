"use client";

export function AppBar({ status, seconds }: { status: string; seconds?: number }) {
  return (
    <header className="h-[56px] flex items-center justify-between px-4 border-b border-border bg-surface">
      <span className="font-semibold tracking-wide">Rehearsal</span>
      <span className="text-text-muted text-sm">{status}</span>
      {seconds !== undefined ? (
        <span className="tabular-nums text-sm" aria-live="polite">
          {String(Math.floor(seconds / 60)).padStart(2, "0")}:{String(seconds % 60).padStart(2, "0")}
        </span>
      ) : (
        <span />
      )}
    </header>
  );
}
