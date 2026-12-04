import { describe, it, expect, beforeEach, vi, afterEach } from "vitest";
import { NextRequest } from "next/server";
import { __resetStoreForTests, createSession, finalizeEvidence } from "@/src/store";
import { POST as sessionPOST } from "@/app/api/realtime/session/route";
import { POST as evidencePOST } from "@/app/api/realtime/evidence/route";
import { POST as usagePOST } from "@/app/api/realtime/usage/route";
import { POST as evaluatePOST } from "@/app/api/evaluate/route";

const sessionId = () => createSession();

/** Builds base64 that decodes to a well-formed JPEG (SOI..EOI) of the given decoded byte length. */
function fakeJpegBase64(decodedBytes: number): string {
  const buf = Buffer.alloc(Math.max(decodedBytes, 4));
  buf[0] = 0xff;
  buf[1] = 0xd8;
  buf[buf.length - 2] = 0xff;
  buf[buf.length - 1] = 0xd9;
  return buf.toString("base64");
}

function jsonRequest(url: string, body: unknown) {
  return new NextRequest(url, { method: "POST", body: JSON.stringify(body), headers: { "Content-Type": "application/json" } });
}

beforeEach(() => {
  __resetStoreForTests();
  process.env.OPENAI_API_KEY = "test-key";
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("/api/realtime/session", () => {
  it("never exposes OPENAI_API_KEY to the returned payload and returns only the ephemeral credential", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response(JSON.stringify({ value: "ephemeral-secret", expires_at: 123 }), { status: 200 })),
    );
    const POST = sessionPOST;
    const response = await POST();
    const body = await response.json();
    expect(body.credential).toBe("ephemeral-secret");
    expect(JSON.stringify(body)).not.toContain("test-key");
    expect(body.sessionId).toBeTruthy();
  });

  it("fails closed (503) when OPENAI_API_KEY is not configured", async () => {
    delete process.env.OPENAI_API_KEY;
    const POST = sessionPOST;
    const response = await POST();
    expect(response.status).toBe(503);
  });

  // The exact GA mint payload verified live on 2026-12-04 (MAMBO-10-04
  // fact 3): audio nesting for voice/transcription/turn detection,
  // truncation and max_output_tokens at the session top level.
  const gaSession = (model: string) => ({
    type: "realtime",
    model,
    audio: {
      input: {
        transcription: { model: "gpt-4o-mini-transcribe" },
        turn_detection: { type: "server_vad" },
      },
      output: { voice: "verse" },
    },
    truncation: { type: "retention_ratio", retention_ratio: 0.8 },
    max_output_tokens: 500,
  });

  const providerError = (status: number, code = "some_error", param: string | null = null) =>
    new Response(JSON.stringify({ error: { type: "invalid_request_error", code, param, message: "boom" } }), { status });

  const mintedOk = () => new Response(JSON.stringify({ value: "ek_test_credential", expires_at: 123 }), { status: 200 });

  const sentBody = (spy: ReturnType<typeof vi.fn>, call: number): unknown =>
    JSON.parse((spy.mock.calls[call]?.[1] as RequestInit).body as string);

  it("serializes the exact GA mint body for the primary mint", async () => {
    const fetchSpy = vi.fn(async () => mintedOk());
    vi.stubGlobal("fetch", fetchSpy);
    const response = await sessionPOST();
    expect(response.status).toBe(200);
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    expect(sentBody(fetchSpy, 0)).toEqual({ session: gaSession("gpt-realtime-2.1") });
  });

  it("serializes the exact GA mint body for the 5xx fallback mint", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const fetchSpy = vi
      .fn()
      .mockResolvedValueOnce(providerError(500, "server_error"))
      .mockResolvedValueOnce(mintedOk());
    vi.stubGlobal("fetch", fetchSpy);
    const response = await sessionPOST();
    const body = await response.json();
    expect(response.status).toBe(200);
    expect(body.model).toBe("gpt-realtime-2.1-mini");
    expect(fetchSpy).toHaveBeenCalledTimes(2);
    expect(sentBody(fetchSpy, 1)).toEqual({ session: gaSession("gpt-realtime-2.1-mini") });
  });

  it.each([400, 401])("provider %d is a non-retryable configuration error (503) with no fallback attempt", async (status) => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const fetchSpy = vi.fn(async () => providerError(status, status === 401 ? "invalid_api_key" : "unknown_parameter"));
    vi.stubGlobal("fetch", fetchSpy);
    const response = await sessionPOST();
    const body = await response.json();
    expect(response.status).toBe(503);
    expect(body.error.code).toBe("configuration");
    expect(body.error.retryable).toBe(false);
    expect(fetchSpy).toHaveBeenCalledTimes(1);
  });

  it("provider 5xx triggers exactly one fallback mint; a second failure is retryable realtime_unavailable", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const fetchSpy = vi.fn(async () => providerError(503, "server_error"));
    vi.stubGlobal("fetch", fetchSpy);
    const response = await sessionPOST();
    const body = await response.json();
    expect(response.status).toBe(502);
    expect(body.error.code).toBe("realtime_unavailable");
    expect(body.error.retryable).toBe(true);
    expect(fetchSpy).toHaveBeenCalledTimes(2);
  });

  it("a non-4xx, non-5xx provider status is retryable realtime_unavailable with no fallback attempt", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const fetchSpy = vi.fn(async () => new Response("moved", { status: 308 }));
    vi.stubGlobal("fetch", fetchSpy);
    const response = await sessionPOST();
    const body = await response.json();
    expect(response.status).toBe(502);
    expect(body.error.code).toBe("realtime_unavailable");
    expect(body.error.retryable).toBe(true);
    expect(fetchSpy).toHaveBeenCalledTimes(1);
  });

  it("network rejection is retryable realtime_unavailable", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => Promise.reject(new TypeError("fetch failed"))));
    const response = await sessionPOST();
    const body = await response.json();
    expect(response.status).toBe(502);
    expect(body.error.code).toBe("realtime_unavailable");
    expect(body.error.retryable).toBe(true);
  });

  it("logs provider status and error.code server-side without leaking any credential material", async () => {
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    vi.stubGlobal("fetch", vi.fn(async () => providerError(401, "invalid_api_key")));
    const response = await sessionPOST();
    expect(response.status).toBe(503);
    const logged = errorSpy.mock.calls.map((call) => call.join(" ")).join("\n");
    expect(logged).toContain("status=401");
    expect(logged).toContain("invalid_api_key");
    expect(logged).not.toContain("test-key");
    expect(logged).not.toContain("ek_");
    expect(logged).not.toContain("sk-");
  });

  it("F4 — rejects an undocumented nested client_secret.value credential shape (502), never falling back to it", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response(JSON.stringify({ client_secret: { value: "nested-secret" }, expires_at: 123 }), { status: 200 })),
    );
    const POST = sessionPOST;
    const response = await POST();
    expect(response.status).toBe(502);
    expect(JSON.stringify(await response.json())).not.toContain("nested-secret");
  });
});

describe("/api/realtime/evidence", () => {
  it("finalizes evidence for a known active session", async () => {
    const POST = evidencePOST;
    const id = sessionId();
    const request = jsonRequest("http://localhost/api/realtime/evidence", {
      sessionId: id,
      evidence: { transcript: [{ id: "t1", timestampMs: 1, source: "participant", text: "hi" }], frames: [] },
    });
    const response = await POST(request);
    const body = await response.json();
    expect(response.status).toBe(200);
    expect(body.acknowledged).toBe(true);
  });

  it("rejects unknown sessions", async () => {
    const POST = evidencePOST;
    const request = jsonRequest("http://localhost/api/realtime/evidence", {
      sessionId: "22222222-2222-4222-8222-222222222222",
      evidence: { transcript: [], frames: [] },
    });
    const response = await POST(request);
    expect(response.status).toBe(404);
  });

  it("rejects malformed/unknown-key evidence", async () => {
    const POST = evidencePOST;
    const id = sessionId();
    const request = jsonRequest("http://localhost/api/realtime/evidence", {
      sessionId: id,
      evidence: { transcript: [], frames: [], unexpectedKey: true },
    });
    const response = await POST(request);
    expect(response.status).toBe(400);
  });

  it("F4 — rejects a frame with a non-JPEG payload instead of finalizing it", async () => {
    const POST = evidencePOST;
    const id = sessionId();
    const request = jsonRequest("http://localhost/api/realtime/evidence", {
      sessionId: id,
      evidence: {
        transcript: [],
        frames: [{ id: "f1", timestampMs: 1, source: "camera", jpegBase64: "notjpeg", width: 640, height: 360 }],
      },
    });
    const response = await POST(request);
    expect(response.status).toBe(400);
  });

  it("F4 — rejects a frame that exceeds the encoded-byte budget instead of finalizing it", async () => {
    const POST = evidencePOST;
    const id = sessionId();
    const request = jsonRequest("http://localhost/api/realtime/evidence", {
      sessionId: id,
      evidence: {
        transcript: [],
        frames: [{ id: "f1", timestampMs: 1, source: "camera", jpegBase64: fakeJpegBase64(100_000), width: 640, height: 360 }],
      },
    });
    const response = await POST(request);
    expect(response.status).toBe(400);
  });

  it("rejects a conflicting replay after finalization (409)", async () => {
    const POST = evidencePOST;
    const id = sessionId();
    const first = jsonRequest("http://localhost/api/realtime/evidence", {
      sessionId: id,
      evidence: { transcript: [{ id: "t1", timestampMs: 1, source: "participant", text: "hi" }], frames: [] },
    });
    await POST(first);
    const conflicting = jsonRequest("http://localhost/api/realtime/evidence", {
      sessionId: id,
      evidence: { transcript: [{ id: "t2", timestampMs: 2, source: "participant", text: "bye" }], frames: [] },
    });
    const response = await POST(conflicting);
    expect(response.status).toBe(409);
  });
});

describe("/api/realtime/usage", () => {
  it("accounts a new monotonic-sequence submission exactly once", async () => {
    const POST = usagePOST;
    const id = sessionId();
    const request = jsonRequest("http://localhost/api/realtime/usage", {
      sessionId: id,
      idempotencyKey: { sessionId: id, sequence: 0 },
      dimensions: { input_text: 1 },
    });
    const response = await POST(request);
    const body = await response.json();
    expect(response.status).toBe(200);
    expect(body.accepted).toBe(true);
    expect(body.replay).toBe(false);
  });

  it("rejects unknown usage dimensions (T12)", async () => {
    const POST = usagePOST;
    const id = sessionId();
    const request = jsonRequest("http://localhost/api/realtime/usage", {
      sessionId: id,
      idempotencyKey: { sessionId: id, sequence: 0 },
      dimensions: { not_a_dimension: 1 },
    });
    const response = await POST(request);
    expect(response.status).toBe(400);
  });

  it("rejects unknown sessions", async () => {
    const POST = usagePOST;
    const id = "33333333-3333-4333-8333-333333333333";
    const request = jsonRequest("http://localhost/api/realtime/usage", {
      sessionId: id,
      idempotencyKey: { sessionId: id, sequence: 0 },
      dimensions: { input_text: 1 },
    });
    const response = await POST(request);
    expect(response.status).toBe(404);
  });
});

describe("/api/evaluate", () => {
  it("validates the request and requires server-owned evidence before any provider call", async () => {
    const fetchSpy = vi.fn();
    vi.stubGlobal("fetch", fetchSpy);
    const POST = evaluatePOST;
    const id = sessionId();
    const response = await POST(jsonRequest("http://localhost/api/evaluate", { sessionId: id }));
    expect(response.status).toBe(409);
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("prohibits client-supplied replacement evidence (request schema has no evidence field)", async () => {
    const POST = evaluatePOST;
    const id = sessionId();
    finalizeEvidence(id, { sessionId: id, transcript: [], frames: [] });
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        new Response(
          JSON.stringify({
            status: "completed",
            output: [
              {
                type: "message",
                content: [
                  {
                    type: "output_text",
                    text: JSON.stringify({
                      summary: "ok",
                      strengths: [],
                      weaknesses: [],
                      categories: [
                        "Presence",
                        "Dress Code",
                        "Body Language",
                        "Communication",
                        "Conversation",
                        "Environment",
                        "Screen Content",
                        "Screen Activity",
                        "Professionalism",
                        "Overall Performance",
                      ].map((name) => ({ name, status: "insufficient_evidence", citations: [] })),
                      observations: [
                        { timestampMs: 0, citation: "x", text: "a" },
                        { timestampMs: 0, citation: "x", text: "b" },
                        { timestampMs: 0, citation: "x", text: "c" },
                      ],
                      recommendations: ["a", "b", "c"],
                    }),
                  },
                ],
              },
            ],
          }),
          { status: 200 },
        ),
      ),
    );
    const requestBody = { sessionId: id, evidence: [{ id: "replacement", timestampMs: 1, source: "camera" }] };
    const response = await POST(jsonRequest("http://localhost/api/evaluate", requestBody));
    // The replacement "evidence" field is simply ignored by the strict request schema.
    expect(response.status).toBe(400);
  });

  it("returns 409 with attempt identity for a concurrent duplicate caller (T9)", async () => {
    const id = sessionId();
    finalizeEvidence(id, { sessionId: id, transcript: [], frames: [] });
    let resolveFetch: ((value: Response) => void) | undefined;
    vi.stubGlobal(
      "fetch",
      vi.fn(() => new Promise<Response>((resolve) => (resolveFetch = resolve))),
    );
    const POST = evaluatePOST;
    const firstPromise = POST(jsonRequest("http://localhost/api/evaluate", { sessionId: id }));
    await new Promise((r) => setTimeout(r, 0));
    const second = await POST(jsonRequest("http://localhost/api/evaluate", { sessionId: id }));
    expect(second.status).toBe(409);
    const secondBody = await second.json();
    expect(secondBody.error.attemptId).toBeTruthy();
    resolveFetch!(new Response(JSON.stringify({ error: { message: "boom" } }), { status: 500 }));
    await firstPromise;
  });

  it("F6 — treats a non-2xx HTTP response as an explicit provider failure even when the payload looks superficially valid", async () => {
    const id = sessionId();
    finalizeEvidence(id, { sessionId: id, transcript: [], frames: [] });
    vi.stubGlobal(
      "fetch",
      vi.fn(
        async () =>
          new Response(
            JSON.stringify({
              status: "completed",
              output: [{ type: "message", content: [{ type: "output_text", text: "{}" }] }],
            }),
            { status: 500 },
          ),
      ),
    );
    const response = await evaluatePOST(jsonRequest("http://localhost/api/evaluate", { sessionId: id }));
    expect(response.status).toBe(502);
    const body = await response.json();
    expect(body.error.code).toBe("provider_error");
  });

  it("F5 — accounts usage for a failed evaluation invocation instead of discarding it", async () => {
    const id = sessionId();
    finalizeEvidence(id, { sessionId: id, transcript: [], frames: [] });
    vi.stubGlobal(
      "fetch",
      vi.fn(
        async () =>
          new Response(JSON.stringify({ error: { message: "boom" }, usage: { input_tokens: 1_000_000, output_tokens: 0 } }), {
            status: 500,
          }),
      ),
    );
    const response = await evaluatePOST(jsonRequest("http://localhost/api/evaluate", { sessionId: id }));
    expect(response.status).toBe(502);

    const usageResponse = await usagePOST(
      jsonRequest("http://localhost/api/realtime/usage", {
        sessionId: id,
        idempotencyKey: { sessionId: id, sequence: 0 },
        dimensions: { input_text: 0 },
      }),
    );
    const usageBody = await usageResponse.json();
    // The failed evaluation invocation's provider usage (0.4 USD at the
    // pinned input_text rate) must already be reflected in the running
    // total; a discarded-usage bug would leave the total (and thus cost) at
    // zero here.
    expect(usageBody.cost).toBeCloseTo(0.4, 5);
  });

  it("F5 — fails closed instead of defaulting to zero cost when a successful evaluation invocation returns no usage", async () => {
    const id = sessionId();
    finalizeEvidence(id, {
      sessionId: id,
      transcript: [{ id: "x", timestampMs: 0, source: "participant", text: "hi" }],
      frames: [],
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(
        async () =>
          new Response(
            JSON.stringify({
              status: "completed",
              output: [
                {
                  type: "message",
                  content: [
                    {
                      type: "output_text",
                      text: JSON.stringify({
                        summary: "ok",
                        strengths: [],
                        weaknesses: [],
                        categories: [
                          "Presence",
                          "Dress Code",
                          "Body Language",
                          "Communication",
                          "Conversation",
                          "Environment",
                          "Screen Content",
                          "Screen Activity",
                          "Professionalism",
                          "Overall Performance",
                        ].map((name) => ({ name, status: "insufficient_evidence", citations: [] })),
                        observations: [
                          { timestampMs: 0, citation: "x", text: "a" },
                          { timestampMs: 0, citation: "x", text: "b" },
                          { timestampMs: 0, citation: "x", text: "c" },
                        ],
                        recommendations: ["a", "b", "c"],
                      }),
                    },
                  ],
                },
              ],
              // No `usage` field at all.
            }),
            { status: 200 },
          ),
      ),
    );
    const response = await evaluatePOST(jsonRequest("http://localhost/api/evaluate", { sessionId: id }));
    expect(response.status).toBe(200);

    const usageResponse = await usagePOST(
      jsonRequest("http://localhost/api/realtime/usage", {
        sessionId: id,
        idempotencyKey: { sessionId: id, sequence: 0 },
        dimensions: { input_text: 1 },
      }),
    );
    const usageBody = await usageResponse.json();
    expect(usageBody.cutoffReached).toBe(true);
  });
});
