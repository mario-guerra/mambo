import { NextRequest, NextResponse } from "next/server";
import { config, estimateEvaluationReservationUsd } from "@/src/config";
import { evaluationRequestSchema, responsesProviderUsageSchema } from "@/src/schemas";
import { evaluationPrompt, extractReportJsonText, validateReport } from "@/src/contracts";
import { boundTranscriptForEvaluation } from "@/src/evidence";
import { parseResponsesOutputText, type EvaluationFailureReason } from "@/src/responsesParser";
import {
  sessionExists,
  capabilityMatches,
  getFinalizedEvidence,
  claimEvaluation,
  settleEvaluationFailure,
  settleEvaluationSuccess,
  accountEvaluationUsage,
  markEvaluationUsageUnpriceable,
  reserveOperation,
  releaseReservation,
} from "@/src/store";

type FailureBody = { error: { code: string; message: string; retryable: boolean; attemptId?: string } };

function failure(
  message: string,
  reason: EvaluationFailureReason | "no_evidence" | "invalid_request",
  attemptId?: string,
): FailureBody {
  return { error: { code: reason, message, retryable: reason !== "spend_cutoff", attemptId } };
}

/**
 * Validates the evaluation request before any provider call, retrieves only
 * server-owned previously-flushed evidence (clients cannot supply
 * replacement evidence), atomically claims an evaluation attempt, and
 * invokes the provider at most once per authorized attempt. Parses the
 * Responses payload by walking output[] -> message -> output_text content
 * parts; refusal, non-completed status, provider error, incomplete output,
 * and truncation are all explicit retryable failures that preserve
 * finalized evidence.
 */
export async function POST(request: NextRequest) {
  let parsedRequest;
  try {
    const raw = await request.text();
    if (raw.length > 10_000) throw new Error("request too large");
    parsedRequest = evaluationRequestSchema.safeParse(JSON.parse(raw));
  } catch {
    return NextResponse.json(failure("Evaluation request was malformed", "invalid_request"), { status: 400 });
  }
  if (!parsedRequest.success) {
    return NextResponse.json(failure("Evaluation request failed validation", "invalid_request"), { status: 400 });
  }

  const { sessionId, capability, retry } = parsedRequest.data;
  if (!sessionExists(sessionId)) {
    return NextResponse.json(failure("Unknown session", "invalid_request"), { status: 404 });
  }
  if (!capabilityMatches(sessionId, capability)) {
    return NextResponse.json(failure("Capability does not match this session", "invalid_request"), { status: 401 });
  }

  const evidence = getFinalizedEvidence(sessionId);
  if (!evidence) {
    return NextResponse.json(failure("No finalized evidence is available for evaluation", "no_evidence"), { status: 409 });
  }

  const claim = claimEvaluation(sessionId, retry);
  if (claim.outcome === "in_flight") {
    return NextResponse.json(failure("An evaluation attempt is already in flight", "invalid_request", claim.attemptId), { status: 409 });
  }
  if (claim.outcome === "cached_success") {
    return NextResponse.json({ report: claim.report, replay: true });
  }
  if (claim.outcome === "cutoff") {
    return NextResponse.json(failure("Session has reached its spend cutoff; evaluation is not admitted", "spend_cutoff"), { status: 409 });
  }

  const attemptId = claim.attemptId;

  // Reserve the evaluation operation before any provider invocation. A
  // denied reservation means admission would breach the 4.50 USD cutoff or
  // the 5.00 USD reservation ceiling; the provider is never called.
  const reservation = reserveOperation(sessionId, attemptId, estimateEvaluationReservationUsd());
  if (!reservation.admitted) {
    settleEvaluationFailure(sessionId, attemptId, "spend_cutoff");
    return NextResponse.json(failure("Evaluation is not admitted under the current spend bounds", "spend_cutoff", attemptId), { status: 409 });
  }

  const bounded = boundTranscriptForEvaluation(evidence.transcript);
  if (!bounded.ok) {
    settleEvaluationFailure(sessionId, attemptId, "oversized_evidence");
    releaseReservation(sessionId, attemptId);
    return NextResponse.json(failure("Evidence transcript exceeds the evaluation byte cap", "invalid_request", attemptId), { status: 409 });
  }
  const boundedEvidence = { ...evidence, transcript: bounded.turns };

  const apiKey = process.env.OPENAI_API_KEY;
  if (!apiKey) {
    settleEvaluationFailure(sessionId, attemptId, "provider_unavailable");
    releaseReservation(sessionId, attemptId); // the provider was never invoked: known zero cost.
    return NextResponse.json(failure("Evaluation provider is not configured", "provider_error", attemptId), { status: 502 });
  }

  const abortController = new AbortController();
  const timeout = setTimeout(() => abortController.abort(), config.evaluationTimeoutMs);

  try {
    const content: Array<Record<string, unknown>> = [{ type: "input_text", text: evaluationPrompt(boundedEvidence) }];
    for (const frame of boundedEvidence.frames) {
      content.push({ type: "input_image", image_url: `data:image/jpeg;base64,${frame.jpegBase64}`, detail: "low" });
    }

    const response = await fetch(`https://${config.providerApiHost}/v1/responses`, {
      method: "POST",
      headers: { Authorization: `Bearer ${apiKey}`, "Content-Type": "application/json" },
      body: JSON.stringify({
        model: config.evaluationModel,
        input: [{ role: "user", content }],
        max_output_tokens: config.evaluationOutputTokenCap,
        // Provider-enforced JSON output; the prompt's output contract
        // (REPORT_OUTPUT_CONTRACT) describes the exact report shape and
        // validateReport still gates every cross-field invariant.
        text: { format: { type: "json_object" } },
      }),
      signal: abortController.signal,
    });

    const providerPayload = await response.json().catch(() => ({ error: { message: "Malformed provider payload" } }));

    // Every authorized provider invocation is accounted exactly once,
    // whether it ultimately succeeds or fails: the provider call itself
    // incurs cost regardless of the outcome. The provider's consumed usage
    // fields are strictly validated (not merely typeof-checked); missing,
    // null, or otherwise unpriceable usage is never defaulted to zero -- it
    // forces the session fail-closed instead (see
    // store.markEvaluationUsageUnpriceable).
    const parsedUsage = responsesProviderUsageSchema.safeParse((providerPayload as { usage?: unknown }).usage);
    const inputTokens = parsedUsage.success ? parsedUsage.data.input_tokens : undefined;
    const outputTokens = parsedUsage.success ? parsedUsage.data.output_tokens : undefined;
    if (typeof inputTokens === "number" && typeof outputTokens === "number") {
      accountEvaluationUsage(sessionId, attemptId, {
        input_text: inputTokens,
        output_text: outputTokens,
      });
    } else {
      markEvaluationUsageUnpriceable(sessionId, attemptId);
    }

    if (!response.ok) {
      const providerMessage = (providerPayload as { error?: { message?: string } }).error?.message;
      settleEvaluationFailure(sessionId, attemptId, "provider_error");
      return NextResponse.json(
        failure(providerMessage ?? `Evaluation provider request failed with status ${response.status}`, "provider_error", attemptId),
        { status: 502 },
      );
    }

    const parsed = parseResponsesOutputText(providerPayload);
    if (!parsed.ok) {
      settleEvaluationFailure(sessionId, attemptId, parsed.reason);
      return NextResponse.json(failure(parsed.message, parsed.reason, attemptId), { status: 502 });
    }

    let reportJson: unknown;
    try {
      reportJson = JSON.parse(extractReportJsonText(parsed.text));
    } catch {
      settleEvaluationFailure(sessionId, attemptId, "invalid_json");
      return NextResponse.json(failure("Evaluation output was not valid JSON", "invalid_json", attemptId), { status: 502 });
    }

    const report = validateReport(reportJson, boundedEvidence);

    settleEvaluationSuccess(sessionId, attemptId, report);
    return NextResponse.json({ report, replay: false });
  } catch (error) {
    // Idempotent per attempt: if usage was already accounted/marked above
    // (e.g. validateReport threw on a received payload) this is a no-op.
    // Otherwise usage is genuinely unknown -- never defaulted to zero --
    // which forces fail-closed cutoff rather than prematurely releasing
    // the reservation, since the provider may still have incurred cost.
    markEvaluationUsageUnpriceable(sessionId, attemptId);
    if ((error as { name?: string }).name === "AbortError") {
      settleEvaluationFailure(sessionId, attemptId, "timeout");
      return NextResponse.json(failure("Evaluation timed out after 60 seconds", "timeout", attemptId), { status: 504 });
    }
    settleEvaluationFailure(sessionId, attemptId, "invalid_report");
    return NextResponse.json(failure("Evaluation report failed validation", "invalid_report", attemptId), { status: 502 });
  } finally {
    clearTimeout(timeout);
  }
}
