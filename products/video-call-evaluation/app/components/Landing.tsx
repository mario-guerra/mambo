"use client";

type ReadinessProps = {
  camera: boolean;
  microphone: boolean;
  screen: boolean;
  consent: boolean;
  startable: boolean;
  message?: string;
  onEnableCameraMic: () => void;
  onShareScreen: () => void;
  onConsentChange: (checked: boolean) => void;
  onStart: () => void;
};

function RequirementCard({ label, ready, action }: { label: string; ready: boolean; action?: React.ReactNode }) {
  return (
    <div className="border border-border bg-surface rounded-md p-3 flex items-center justify-between">
      <div>
        <p className="font-medium">{label}</p>
        <p className={`text-sm ${ready ? "text-success" : "text-text-muted"}`}>{ready ? "Ready" : "Not ready"}</p>
      </div>
      {action}
    </div>
  );
}

export function Landing({
  camera,
  microphone,
  screen,
  consent,
  startable,
  message,
  onEnableCameraMic,
  onShareScreen,
  onConsentChange,
  onStart,
}: ReadinessProps) {
  return (
    <section className="max-w-3xl mx-auto p-4 flex flex-col gap-3">
      <h1 className="text-2xl font-semibold mt-2">Prepare your session</h1>
      <p className="text-text-muted">
        Start requires a live camera, live microphone, live screen share, and explicit consent to live AI evaluation.
      </p>
      <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
        <RequirementCard
          label="Camera & microphone"
          ready={camera && microphone}
          action={
            <button className="rounded-sm bg-accent text-accent-contrast px-2 py-1" onClick={onEnableCameraMic}>
              Enable
            </button>
          }
        />
        <RequirementCard
          label="Screen sharing"
          ready={screen}
          action={
            <button className="rounded-sm bg-accent text-accent-contrast px-2 py-1" onClick={onShareScreen}>
              Share
            </button>
          }
        />
      </div>
      <div className="border border-border bg-surface rounded-md p-3">
        <label className="flex items-center gap-2">
          <input type="checkbox" checked={consent} onChange={(e) => onConsentChange(e.target.checked)} />I consent to a
          live, recorded-evidence AI evaluation of this rehearsal session.
        </label>
      </div>
      <button
        className="w-full rounded-md bg-accent text-accent-contrast py-3 text-lg font-semibold disabled:opacity-60"
        disabled={!startable}
        onClick={onStart}
      >
        Start Session
      </button>
      {!startable && (
        <p className="text-text-muted text-sm">
          Enable camera and microphone, share your screen, and give consent to start.
        </p>
      )}
      {message && (
        <p role="alert" className="text-danger text-sm">
          {message}
        </p>
      )}
    </section>
  );
}
