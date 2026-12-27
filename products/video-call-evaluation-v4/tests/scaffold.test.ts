// @vitest-environment jsdom
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import RootLayout from "../app/layout";
import HomePage from "../app/page";
import tailwindConfig from "../tailwind.config";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("product entry point", () => {
  it("renders the live rehearsal application shell with setup controls and no placeholder copy", () => {
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue({
        ok: true,
        json: async () => ({
          schema_version: "readiness.v1",
          decisionId: "test-decision",
          state: "blocked",
          capturePermitted: false,
          reasonCodes: ["CONFIG_UNVERIFIABLE"],
          evaluatedAt: "2026-12-27T00:00:00.000Z",
          validUntil: "2026-12-27T00:15:00.000Z",
          window: { durationMinutes: 10, settlementGraceMinutes: 5 },
          binding: {
            org: "test",
            project: "test",
            model: "gpt-realtime",
            transportContract: "server-owned-websocket.v1",
          },
          providerPosture: { summary: "Unverified deployment" },
          policyVersion: "readiness.v1",
        }),
      }),
    );

    render(createElement(HomePage));

    const heading = screen.getByRole("heading", {
      level: 1,
      name: "Rehearsal v4",
    });
    expect(heading.textContent).toBe("Rehearsal v4");
    expect(
      screen.queryByText(
        "Placeholder entry point for the interview-rehearsal product.",
      ),
    ).toBeNull();
    expect(screen.getByRole("button", { name: "Start rehearsal" })).toBeTruthy();
  });

  it("renders the application inside the root document layout", () => {
    const markup = renderToStaticMarkup(
      createElement(RootLayout, null, createElement(HomePage)),
    );

    expect(markup).toContain('<html lang="en">');
    expect(markup).toContain(
      '<h1 class="text-2xl font-semibold">Rehearsal v4</h1>',
    );
    expect(markup).not.toContain("Placeholder entry point");
  });
});

describe("tailwind content scanning", () => {
  it("scans the app, components, and src globs exactly once each", () => {
    const content: unknown = tailwindConfig.content;
    const entries = Array.isArray(content) ? content : [];
    const globs = entries.filter(
      (entry): entry is string => typeof entry === "string",
    );

    expect(globs).toEqual([
      "./app/**/*.{ts,tsx}",
      "./components/**/*.{ts,tsx}",
      "./src/**/*.{ts,tsx}",
    ]);
    for (const glob of [
      "./app/**/*.{ts,tsx}",
      "./components/**/*.{ts,tsx}",
      "./src/**/*.{ts,tsx}",
    ]) {
      expect(globs.filter((entry) => entry === glob)).toHaveLength(1);
    }
  });
});

describe("root layout studio canvas", () => {
  it("applies the slate page canvas classes on the body", () => {
    const markup = renderToStaticMarkup(
      createElement(RootLayout, null, createElement("div", null, "content")),
    );

    expect(markup).toContain(
      '<body class="bg-slate-50 text-slate-900 antialiased">',
    );
  });
});
