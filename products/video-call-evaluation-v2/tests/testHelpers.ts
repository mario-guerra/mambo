import { beforeEach } from "vitest";
import { __resetAuthorityStateForTests } from "@/src/authority";

/** Resets the process-local authority singleton before every test in a suite. */
export function resetAuthorityBeforeEachTest(): void {
  beforeEach(() => {
    __resetAuthorityStateForTests();
  });
}

/** A syntactically valid, never-issued session id, for "unknown session" tests. */
export const NEVER_ISSUED_SESSION_ID = "00000000-0000-4000-8000-000000000000";
