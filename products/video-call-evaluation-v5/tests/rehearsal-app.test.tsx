import { readFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

import {
  DEFAULT_DURATION_MINUTES,
  DEFAULT_SPEND_CAP_DOLLARS,
  SOURCE_KINDS,
} from "../lib/contracts";
import HomePage from "../app/page";
import { RehearsalApp } from "../components/RehearsalApp";

const PRODUCT_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);

describe("wired participant entry point", () => {
  it("renders the complete application through RehearsalApp without placeholder text or success claims", () => {
    const fetchSpy = vi.fn(() => {
      throw new Error("the entry point must not issue requests while rendering");
    });
    vi.stubGlobal("fetch", fetchSpy);
    try {
      const html = renderToStaticMarkup(createElement(HomePage));

      expect(html).toContain("Rehearsal v5");
      expect(html).toContain('data-rehearsal-app="true"');
      expect(html).toContain("Set up rehearsal");
      expect(html).toContain('id="setup-topic"');
      expect(html).toContain('id="setup-preset"');
      expect(html).toContain("Capture and retention disclosure");
      expect(html).toContain("Capture sources");
      expect(html).toContain('data-action="start-rehearsal"');
      expect(html.toLowerCase()).not.toContain("placeholder");
      expect(html).not.toContain('data-readiness="permitted"');
      expect(fetchSpy).not.toHaveBeenCalled();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("renders provider_blocked exactly once during setup and only through SetupView", () => {
    const html = renderToStaticMarkup(createElement(RehearsalApp));

    expect((html.match(/provider_blocked/g) ?? []).length).toBe(1);
    expect((html.match(/data-state="provider_blocked"/g) ?? []).length).toBe(1);
    expect((html.match(/Provider blocked/g) ?? []).length).toBe(1);
    expect(html).toContain("unverifiable_configuration");
    expect(html).toContain("Recheck readiness");
  });

  it("starts from contract defaults with microphone required and capture controls gated", () => {
    const html = renderToStaticMarkup(createElement(RehearsalApp));
    const inputTags = (name: string) =>
      (html.match(/<input[^>]*>/g) ?? []).filter((tag) =>
        tag.includes(`name="${name}"`),
      );
    const checkedValue = (name: string) => {
      const radios = inputTags(name).filter((tag) =>
        tag.includes('checked=""'),
      );
      expect(radios).toHaveLength(1);
      return radios[0].match(/value="([^"]*)"/)?.[1];
    };

    expect(checkedValue("duration-minutes")).toBe(
      String(DEFAULT_DURATION_MINUTES),
    );
    expect(checkedValue("spend-cap-dollars")).toBe(
      String(DEFAULT_SPEND_CAP_DOLLARS),
    );
    expect(
      html.match(
        /<button[^>]*data-enable-source="[^"]+"[^>]*\sdisabled=""/g,
      ) ?? [],
    ).toHaveLength(SOURCE_KINDS.length);
    expect(html).toMatch(
      /<button[^>]*data-action="start-rehearsal"[^>]*\sdisabled=""/,
    );
  });

  it("keeps RehearsalApp a view mapper with no route literals, hooks, or duplicate notice", async () => {
    const source = await readFile(
      path.join(PRODUCT_ROOT, "components", "RehearsalApp.tsx"),
      "utf8",
    );

    expect(source).toContain("SetupView");
    expect(source).toContain("InterviewView");
    expect(source).toContain("StateView");
    expect(source).toContain("ReportView");
    expect(source).toContain("useRehearsalApp");
    expect(source).not.toMatch(/\bfetch\s*\(/);
    expect(source).not.toMatch(/\/api\//);
    expect(source).not.toContain("provider_blocked");
    expect(source).not.toMatch(/\buse(State|Effect|Reducer|Ref|Callback|Memo)\s*\(/);
    expect(source).not.toMatch(/\b(localStorage|sessionStorage|indexedDB)\b/);
    expect(source).not.toMatch(/\b(getUserMedia|getDisplayMedia|mediaDevices)\b/);
    expect(source).not.toMatch(/from\s+["']next\//);
    expect(source).not.toMatch(/\b(TODO|FIXME)\b/);
    expect(source.toLowerCase()).not.toContain("placeholder");
  });
});
