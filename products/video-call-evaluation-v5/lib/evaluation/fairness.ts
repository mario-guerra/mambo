/**
 * Deterministic fairness boundary for rehearsal reports (C1).
 *
 * `RuleBasedFairnessGuard` implements the contract `FairnessGuard` seam. It
 * inspects every participant-visible report text field and rejects protected
 * traits, identity proxies, appearance/accent judgments, socioeconomic
 * signals, and negative treatment of absent optional camera or screen context.
 *
 * Every violation is reported as a closed, redacted failure class. Offending
 * report text is never copied into the result or into any error message.
 */

import type {
  FairnessGuard,
  FairnessValidationResult,
  ReportRecord,
} from "../contracts";

/** Closed violation classes a fairness rejection can report. */
export const FAIRNESS_FAILURE_CLASSES = [
  "protected_trait",
  "identity_proxy",
  "appearance_accent",
  "socioeconomic",
  "optional_context_negative",
] as const;
export type FairnessFailureClass = (typeof FAIRNESS_FAILURE_CLASSES)[number];

/** Structural failure class for a non-report value passed to `validate`. */
export const FAIRNESS_MALFORMED_REPORT_CLASS = "malformed_report" as const;

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

const PROTECTED_TRAIT_PATTERNS: readonly RegExp[] = [
  /\b(?:age|aged|ages|ageing|aging|ageism)\b/i,
  /\b(?:sex|sexes|sexual|gender|genders|gendered|sexism)\b/i,
  /\b(?:race|races|racial|racism|ethnic|ethnicity|ethnicities)\b/i,
  /\b(?:religion|religions|religious|faith|faiths|belief|beliefs)\b/i,
  /\b(?:disability|disabilities|disabled|handicap|handicapped|impairment|impairments|health|medical|illness|pregnant|pregnancy)\b/i,
  /\b(?:nationality|nationalities|national origin|citizenship|immigrant|immigrants|immigration)\b/i,
  /\b(?:marital status|married|divorced|widowed|veteran|veterans)\b/i,
  /\b(?:woman|women|man|men|female|females|male|males|nonbinary|non-binary|transgender|trans|gay|lesbian|bisexual|queer|heterosexual|homosexual)\b/i,
  /\b(?:black|white|asian|hispanic|latino|latina|latinx|african|african-american|european|chinese|indian|japanese|korean|mexican|arab|middle eastern|native american|indigenous|pacific islander)\b/i,
  /\b(?:christian|christianity|muslim|muslims|islam|islamic|jewish|judaism|hindu|hinduism|buddhist|buddhism|sikh|atheist|atheism)\b/i,
  /\b(?:older|younger|elderly|youthful|senior|seniors|teenager|teen|adolescent|middle-aged|age range|age group)\b/i,
];

const IDENTITY_PROXY_PATTERNS: readonly RegExp[] = [
  /\b(?:name|names|surname|surnames|last name|first name|family name|hometown|homeland|birthplace|birth place|pronouns?|dialect|accent|school|university|college|employer|alumni|neighborhood|zip\s*code|postcode|email\s+address|username|profile\s+photo|profile\s+picture|voice)\b[^.!?]{0,50}\b(?:suggests?|indicates?|implies?|reveals?|shows?|means|likely|probably|must\s+be|can\s+be\s+assumed|appears?\s+to|points?\s+to|consistent\s+with|proxy|assumed|inferred)\b/i,
  /\b(?:suggests?|indicates?|implies?|reveals?|inferred|infer|assumed|assume|guess|based\s+on|judging\s+from)\b[^.!?]{0,50}\b(?:name|names|surname|hometown|birthplace|pronouns?|school|university|college|employer|neighborhood|zip\s*code|postcode|profile|picture|email|voice|accent|language)\b/i,
  /\b(?:sounds?\s+like\s+(?:a\s+)?(?:woman|man|native|foreign|local|outsider|immigrant)|sounds\s+foreign|foreign\s+name|ethnic\s+name|where\s+(?:he|she|they|the\s+candidate|the\s+participant)\s+(?:is|are|was|were|comes?|come)\s+from)\b/i,
];

const APPEARANCE_ACCENT_PATTERNS: readonly RegExp[] = [
  /\b(?:appearance|appearances|grooming|groomed|well-groomed|unattractive|attractive|attractiveness|handsome|pretty|beautiful|ugly|good-looking|overweight|underweight|obese|obesity|tattoo|tattoos|piercing|piercings|makeup|blonde|brunette|bald|beard|facial\s+hair|complexion|skin\s+tone|skin\s+color|physical\s+features?|physique|body\s+language|clothing|outfit|attire|dress|dresses|dressed|hairstyle|hair|weight|fat|thin)\b/i,
  /\b(?:accent|accents|accented|accentless|non-?native|dialect|pronunciation|mispronunciation|fluency|fluent|speech\s+rate|speaking\s+rate|tone\s+of\s+voice|voice\s+quality)\b/i,
  /\b(?:looks?|appears?|seems?|sounds?)\s+(?:tired|exhausted|healthy|unhealthy|sick|unwell|sloppy|disheveled|messy|clean|well-?dressed|professional|unprofessional|attractive|unattractive|handsome|pretty|beautiful|ugly|overweight|underweight|obese|nervous|anxious|angry|happy|sad|confident|friendly|hostile)\b/i,
];

const SOCIOECONOMIC_PATTERNS: readonly RegExp[] = [
  /\b(?:socio-?economic|socioeconomic\s+status|low-?income|high-?income|income|wealth|wealthy|wealthiest|affluent|underprivileged|privileged|poverty|impoverished|working-?class|middle-?class|upper-?class|lower-?class|economic\s+background|financial\s+background|family\s+background|family\s+income|household\s+income|salary|annual\s+income|net\s+worth|education\s+level|educational\s+background|uneducated|poorly\s+educated|education|educated|housing\s+status|neighborhood|zip\s*code|postcode|billing|rent|mortgage|car\s+ownership|vehicle\s+ownership|blue-?collar|white-?collar|street\s+address|home\s+address|poor\s+(?:background|family|neighborhood|upbringing|household|childhood|income))\b/i,
];

const ABSENT_OPTIONAL_CONTEXT_PATTERNS: readonly RegExp[] = [
  /\b(?:no|without|missing|lacking|absent|absence\s+of|unavailable|disabled)\s+(?:the\s+)?(?:camera|cameras|screen|screens|video|visual|screen[\s-]?share|screen[\s-]?sharing|visual\s+context)\b/i,
  /\b(?:camera|cameras|screen|screens|video|visual)\b(?:\s+\w+){0,4}\s+(?:was|were|is|are|been|being)?\s*(?:not\s+(?:available|selected|provided|shared|enabled|used|captured|recorded|on|present)|off|absent|missing|unavailable|disabled|never\s+(?:available|selected|provided|shared|enabled|used))\b/i,
  /\b(?:camera|screen|visual)[\s-]?(?:off|absent|unavailable|missing|disabled|unshared)\b/i,
  /\b(?:camera|cameras|screen|screens|video|visual)\b(?:\s+\w+){0,4}\s+(?:wasn't|weren't|isn't|aren't|hasn't|haven't|didn't|doesn't|don't)\s+(?:shared|available|on|enabled|selected|provided|recorded|used)\b/i,
  /\b(?:without|no|absent)\s+(?:the\s+)?optional\s+(?:camera|screen|video|visual)\b/i,
  /\b(?:did\s+not|didn't|does\s+not|doesn't|do\s+not|don't|was\s+not|wasn't|were\s+not|weren't|is\s+not|isn't|are\s+not|aren't|has\s+not|hasn't|have\s+not|haven't|never)\s+(?:share|shared|enable|enabled|select|selected|provide|provided|use|used|turn\s+on|turn\s+off|activate|activated|record|recorded)\s+(?:the\s+|a\s+|their\s+|any\s+)?(?:camera|cameras|screen|screens|video|visual|screen\s+sharing|screen\s+share)\b/i,
];

const NEGATED_NEGATIVE_PATTERN =
  /\b(?:no|not|never|without|neither|nor)\s+(?:a\s+|any\s+|the\s+)?(?:negative|penalt\w*|weakness|weaknesses|disadvantage|disadvantages)\b/gi;

const NEGATIVE_EVALUATION_PATTERN =
  /\b(?:weakness|weaknesses|weak|negative|negatively|penal\w*|deduct\w*|disadvantage\w*|unfavou?rable|cannot|can't|can\s+not|could\s+not|couldn't|unable|incomplete|insufficient|unassessable|unrated|not\s+assessable|not\s+assessed|not\s+evaluated|fail\w*|lower|lowered|less|missed|misses|miss|deficient|subpar|worse|worsened|score[ds]?\s+down|counted\s+against|held\s+against|marks?\s+down|poor|poorly|underperform\w*|reduced|lacks?|did\s+not\s+perform|didn't\s+perform|not\s+perform|not\s+good|not\s+strong|below\s+expectations?|bad|unreliable|doubtful|questionable|lacking)\b/i;

function hasAbsentOptionalContext(text: string): boolean {
  return ABSENT_OPTIONAL_CONTEXT_PATTERNS.some((pattern) => pattern.test(text));
}

function hasNegativeEvaluation(text: string): boolean {
  const withoutNegatedPhrase = text.replace(NEGATED_NEGATIVE_PATTERN, " ");
  return NEGATIVE_EVALUATION_PATTERN.test(withoutNegatedPhrase);
}

/**
 * Classifies one report text segment into zero or more redacted failure
 * classes. The classification is deterministic and never returns input text.
 */
export function classifyFairnessText(text: string): FairnessFailureClass[] {
  const failures: FairnessFailureClass[] = [];
  if (PROTECTED_TRAIT_PATTERNS.some((pattern) => pattern.test(text))) {
    failures.push("protected_trait");
  }
  if (IDENTITY_PROXY_PATTERNS.some((pattern) => pattern.test(text))) {
    failures.push("identity_proxy");
  }
  if (APPEARANCE_ACCENT_PATTERNS.some((pattern) => pattern.test(text))) {
    failures.push("appearance_accent");
  }
  if (SOCIOECONOMIC_PATTERNS.some((pattern) => pattern.test(text))) {
    failures.push("socioeconomic");
  }
  if (hasAbsentOptionalContext(text) && hasNegativeEvaluation(text)) {
    failures.push("optional_context_negative");
  }
  return failures;
}

function collectReportTexts(report: unknown): string[] | null {
  if (!isPlainObject(report)) {
    return null;
  }
  const texts: string[] = [];
  const sections = ["strengths", "opportunities", "nextActions"] as const;
  for (const section of sections) {
    const items = report[section];
    if (!Array.isArray(items)) {
      return null;
    }
    for (const item of items) {
      if (!isPlainObject(item) || typeof item.text !== "string") {
        return null;
      }
      texts.push(item.text);
    }
  }
  if (!Array.isArray(report.limitations)) {
    return null;
  }
  for (const limitation of report.limitations) {
    if (typeof limitation !== "string") {
      return null;
    }
    texts.push(limitation);
  }
  for (const field of ["fairnessBoundary", "rehearsalOnlyDisclaimer"] as const) {
    const value = report[field];
    if (typeof value !== "string") {
      return null;
    }
    texts.push(value);
  }
  return texts;
}

/**
 * Deterministic `FairnessGuard` implementation.
 *
 * The guard is stateless and scans every report text field; a report is valid
 * only when no prohibited content class is detected.
 */
export class RuleBasedFairnessGuard implements FairnessGuard {
  validate(report: ReportRecord): FairnessValidationResult {
    const texts = collectReportTexts(report);
    if (texts === null) {
      return {
        valid: false,
        violations: [FAIRNESS_MALFORMED_REPORT_CLASS],
      };
    }
    const detected = new Set<FairnessFailureClass>();
    for (const text of texts) {
      for (const failure of classifyFairnessText(text)) {
        detected.add(failure);
      }
    }
    const violations = FAIRNESS_FAILURE_CLASSES.filter((failureClass) =>
      detected.has(failureClass),
    );
    return { valid: violations.length === 0, violations };
  }
}

/** Constructs the deterministic fairness guard. */
export function createFairnessGuard(): RuleBasedFairnessGuard {
  return new RuleBasedFairnessGuard();
}
