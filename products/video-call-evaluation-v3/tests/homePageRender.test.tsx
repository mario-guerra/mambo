// @vitest-environment jsdom
import { describe, it, expect, afterEach } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import Page from "@/app/page";

afterEach(() => {
  cleanup();
});

/**
 * Renders the real root page component (`app/page.tsx`), unmodified and
 * undriven by any mock: it computes its readiness decision directly from
 * the shared `blockedReadiness` domain factory (the real production
 * verification pipeline, with every live-facts/attestation/policy source
 * absent), so these assertions would fail if the page stopped rendering
 * that decision, rendered a different one, or ever added a control that
 * implied live capability.
 */
describe("real page render boundary — baseline blocked readiness", () => {
  it("renders participant-readable blocked messaging", () => {
    render(<Page />);

    expect(screen.getByText(/provider verification is required/i)).toBeTruthy();
    expect(screen.getByText(/Blocked/i)).toBeTruthy();
  });

  it("renders the live_provider_facts_absent reason, derived solely from the server-provided reasons list", () => {
    render(<Page />);

    expect(screen.getByTestId("readiness-reasons").textContent).toContain("live_provider_facts_absent");
  });

  it("does not claim capture or interview capability is available", () => {
    render(<Page />);

    const body = document.body.textContent ?? "";
    expect(body).not.toMatch(/start (the )?interview/i);
    expect(body).not.toMatch(/join (the )?call/i);
    expect(body).not.toMatch(/capture is (enabled|available)/i);
    expect(body).not.toMatch(/ready to (start|begin)/i);
  });

  it("renders no actionable media or capture controls", () => {
    render(<Page />);

    // No interactive element of any kind exists on this baseline blocked
    // view: no button, checkbox, link, or text input that could start,
    // enable, or configure capture.
    expect(screen.queryAllByRole("button")).toHaveLength(0);
    expect(screen.queryAllByRole("checkbox")).toHaveLength(0);
    expect(screen.queryAllByRole("link")).toHaveLength(0);
    expect(document.querySelectorAll("input, textarea, select")).toHaveLength(0);

    // The copy may name microphone/camera/screen share only to disclaim
    // their unavailability; it must never phrase them as an available
    // action (e.g. "Enable camera", "Share your screen", "Turn on
    // microphone").
    const body = document.body.textContent ?? "";
    expect(body).not.toMatch(/enable (your )?(camera|microphone)/i);
    expect(body).not.toMatch(/turn on (your )?(camera|microphone)/i);
    expect(body).not.toMatch(/share (your )?screen/i);
    expect(body).not.toMatch(/grant (camera|microphone) (access|permission)/i);
  });

  it("never exposes a signature, attestation payload, or public-key body in the rendered page", () => {
    render(<Page />);

    const body = document.body.textContent ?? "";
    expect(body).not.toMatch(/signature/i);
    expect(body).not.toMatch(/publicKey/i);
    expect(body.toLowerCase()).not.toContain("api_key");
    expect(body.toLowerCase()).not.toContain("credential");
  });
});
