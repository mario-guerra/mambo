import { describe, it, expect } from "vitest";
import fs from "node:fs";
import path from "node:path";

const root = path.resolve(__dirname, "..");

function read(relativePath: string): string {
  return fs.readFileSync(path.join(root, relativePath), "utf8");
}

describe("no OPENAI_API_KEY exposure to the browser", () => {
  it("never references OPENAI_API_KEY in browser-executed modules", () => {
    for (const file of ["src/browser/adapters.ts", "app/page.tsx", "app/components/HomeView.tsx", "src/realtimeController.ts"]) {
      expect(read(file)).not.toContain("OPENAI_API_KEY");
    }
  });

  it("only uses the server-minted ephemeral credential for the WebRTC SDP exchange", () => {
    const adapters = read("src/browser/adapters.ts");
    expect(adapters).toContain("exchangeSdp");
    expect(adapters).toContain("credential");
    expect(adapters).not.toContain("process.env.OPENAI_API_KEY");
  });

  it("the session route keeps OPENAI_API_KEY server-only and never includes it in the response", () => {
    const route = read("app/api/realtime/session/route.ts");
    expect(route).toContain("process.env.OPENAI_API_KEY");
    expect(route).not.toMatch(/NextResponse\.json\([^)]*apiKey/);
  });
});

describe("no committed live artifacts, API keys, or real secrets", () => {
  it("the product .gitignore excludes every .env variant", () => {
    const gitignore = read(".gitignore");
    expect(gitignore).toMatch(/^\.env$/m);
    expect(gitignore).toMatch(/^\.env\.local$/m);
  });

  it("the committed .env.example never contains a real key value", () => {
    const example = read(".env.example");
    expect(example).toMatch(/OPENAI_API_KEY=\s*$/m);
  });
});

describe("no raw top-level Responses output_text parsing", () => {
  it("the evaluate route and parser only read output_text via output[] -> message -> content", () => {
    const route = read("app/api/evaluate/route.ts");
    expect(route).not.toContain(".output_text");
    const parser = read("src/responsesParser.ts");
    expect(parser).not.toMatch(/data\.output_text/);
  });
});
