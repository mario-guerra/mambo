// @vitest-environment jsdom
import { renderToStaticMarkup } from "react-dom/server";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import RootLayout from "../app/layout";
import HomePage from "../app/page";

afterEach(cleanup);

describe("product scaffold", () => {
  it("renders the placeholder home page with an accessible heading", () => {
    render(<HomePage />);

    const heading = screen.getByRole("heading", { name: "Rehearsal v4" });
    expect(heading).toBeTruthy();
    expect(
      screen.getByText(
        "Placeholder entry point for the interview-rehearsal product.",
      ),
    ).toBeTruthy();
  });

  it("renders page content inside the root document layout", () => {
    const markup = renderToStaticMarkup(
      <RootLayout>
        <HomePage />
      </RootLayout>,
    );

    expect(markup).toContain('<html lang="en">');
    expect(markup).toContain(
      "<h1 class=\"text-2xl font-semibold\">Rehearsal v4</h1>",
    );
  });
});
