import { describe, it, expect } from "vitest";
import { classifyAcquisitionError } from "@/src/media/acquisitionErrorClassification";
import { MediaApiUnavailableError } from "@/src/media/browserMediaAdapter";

/**
 * A genuine platform `DOMException`, exactly what a real
 * `getUserMedia`/`getDisplayMedia` rejection carries
 * (https://developer.mozilla.org/en-US/docs/Web/API/MediaDevices/getUserMedia#exceptions).
 * Deliberately not a duck-typed `{ name }` stand-in: the classifier
 * must verify real `DOMException` identity, not just a matching `name`
 * string (see `unverified-error-name-classification` tests below).
 */
function domException(name: string): DOMException {
  return new DOMException(`simulated ${name}`, name);
}

describe("classifyAcquisitionError — permission/policy rejection", () => {
  it("classifies NotAllowedError as denied", () => {
    expect(classifyAcquisitionError(domException("NotAllowedError"))).toBe("denied");
  });

  it("classifies SecurityError as denied", () => {
    expect(classifyAcquisitionError(domException("SecurityError"))).toBe("denied");
  });
});

describe("classifyAcquisitionError — verified API absence and device unavailability", () => {
  it("classifies MediaApiUnavailableError as unavailable", () => {
    expect(classifyAcquisitionError(new MediaApiUnavailableError("no getUserMedia"))).toBe("unavailable");
  });

  it("classifies NotFoundError as unavailable", () => {
    expect(classifyAcquisitionError(domException("NotFoundError"))).toBe("unavailable");
  });

  it("classifies NotReadableError as unavailable", () => {
    expect(classifyAcquisitionError(domException("NotReadableError"))).toBe("unavailable");
  });

  it("classifies OverconstrainedError as unavailable", () => {
    expect(classifyAcquisitionError(domException("OverconstrainedError"))).toBe("unavailable");
  });
});

describe("classifyAcquisitionError — acquisition abort", () => {
  it("classifies AbortError as abort", () => {
    expect(classifyAcquisitionError(domException("AbortError"))).toBe("abort");
  });
});

describe("classifyAcquisitionError — unknown failure fails closed", () => {
  it("classifies an unrecognized DOMException name as unknown", () => {
    expect(classifyAcquisitionError(domException("InvalidStateError"))).toBe("unknown");
  });

  it("classifies a plain Error as unknown", () => {
    expect(classifyAcquisitionError(new TypeError("boom"))).toBe("unknown");
  });

  it("classifies a thrown non-object value as unknown", () => {
    expect(classifyAcquisitionError("boom")).toBe("unknown");
    expect(classifyAcquisitionError(undefined)).toBe("unknown");
    expect(classifyAcquisitionError(null)).toBe("unknown");
  });

  it("classifies an object with a non-string name as unknown", () => {
    expect(classifyAcquisitionError({ name: 42 })).toBe("unknown");
  });
});

describe("classifyAcquisitionError — spoofed non-DOMException errors fail closed (unverified-error-name-classification)", () => {
  it("classifies a plain object carrying a recognized denied name as unknown, not denied", () => {
    expect(classifyAcquisitionError({ name: "NotAllowedError" })).toBe("unknown");
  });

  it("classifies a plain object carrying a recognized unavailable name as unknown, not unavailable", () => {
    expect(classifyAcquisitionError({ name: "NotFoundError" })).toBe("unknown");
  });

  it("classifies a plain object carrying a recognized abort name as unknown, not abort", () => {
    expect(classifyAcquisitionError({ name: "AbortError" })).toBe("unknown");
  });

  it("classifies a plain Error subclass carrying a recognized name as unknown: only a genuine DOMException verifies", () => {
    class SpoofedError extends Error {
      constructor(name: string) {
        super(`spoofed ${name}`);
        this.name = name;
      }
    }
    expect(classifyAcquisitionError(new SpoofedError("NotAllowedError"))).toBe("unknown");
  });
});
