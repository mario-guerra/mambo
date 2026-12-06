// @vitest-environment jsdom
import { describe, it, expect, afterEach, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import { Results } from "@/app/components/Results";

afterEach(() => {
  cleanup();
});

describe("Results — spend-cutoff explanation vs. retryable failure (manual retry eligibility)", () => {
  it("renders a spend-cutoff-specific explanation and never offers Retry Evaluation when the failure is a spend cutoff", () => {
    render(
      <Results
        onCopy={vi.fn()}
        onStartNew={vi.fn()}
        onRetry={vi.fn()}
        failure={{ message: "Session has reached its spend cutoff; evaluation is not admitted", code: "spend_cutoff", retryable: false }}
      />,
    );
    expect(screen.getByText("Spend cutoff reached")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Retry Evaluation" })).toBeNull();
    expect(screen.getByRole("button", { name: "Start New Session" })).toBeTruthy();
  });

  it("offers manual Retry Evaluation for a retryable, non-cutoff evaluation failure", () => {
    render(
      <Results
        onCopy={vi.fn()}
        onStartNew={vi.fn()}
        onRetry={vi.fn()}
        failure={{ message: "Evaluation timed out after 60 seconds", code: "timeout", retryable: true }}
      />,
    );
    expect(screen.getByRole("button", { name: "Retry Evaluation" })).toBeTruthy();
  });

  it("does not offer Retry Evaluation for a non-retryable, non-cutoff failure (e.g. a discarded invalid report)", () => {
    render(
      <Results
        onCopy={vi.fn()}
        onStartNew={vi.fn()}
        onRetry={vi.fn()}
        failure={{ message: "Evaluation report failed validation", code: "invalid_report", retryable: false }}
      />,
    );
    expect(screen.queryByRole("button", { name: "Retry Evaluation" })).toBeNull();
  });
});
