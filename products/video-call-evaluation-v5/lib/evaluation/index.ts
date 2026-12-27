/**
 * C1 evaluation module public surface
 * (MAMBO-57569-04-C1EVALUATION).
 */

export {
  EVALUATION_FAILURE_REASONS,
  EVALUATION_REASON_ERROR_CODES,
  EvaluationError,
  isEvaluationError,
} from "./errors";
export type { EvaluationFailureReason } from "./errors";
export {
  FAIRNESS_FAILURE_CLASSES,
  FAIRNESS_MALFORMED_REPORT_CLASS,
  RuleBasedFairnessGuard,
  classifyFairnessText,
  createFairnessGuard,
} from "./fairness";
export type { FairnessFailureClass } from "./fairness";
export { evidenceText, validateEvidenceForSession } from "./evidence";
export {
  freezeReport,
  isReportExpired,
  validateReportContent,
  validateReportGrounding,
} from "./report";
export {
  InMemoryReportStore,
  createInMemoryReportStore,
} from "./report-store";
export type { ReportStore } from "./report-store";
export { InMemoryEvaluator, createEvaluator } from "./evaluator";
export type { EvaluatorDependencies } from "./evaluator";
