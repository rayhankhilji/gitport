// SPEC conformance: every spec/fixtures/*.toml must match its *.expected.json.
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { computeRisk, parseManifest } from "../src/manifest";

const FIXTURES = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "spec", "fixtures");
const tomls = readdirSync(FIXTURES).filter((f) => f.endsWith(".toml")).sort();

interface Expected {
  valid: boolean;
  score?: number;
  grade?: string;
  reasons?: string[];
}

describe("spec/fixtures conformance", () => {
  it("finds fixtures", () => {
    expect(tomls.length).toBeGreaterThan(0);
  });

  for (const file of tomls) {
    it(file, () => {
      const text = readFileSync(join(FIXTURES, file), "utf8");
      const expected = JSON.parse(
        readFileSync(join(FIXTURES, file.replace(/\.toml$/, ".expected.json")), "utf8"),
      ) as Expected;
      const result = parseManifest(text);
      expect(result.valid, result.errors.join("; ")).toBe(expected.valid);
      if (!expected.valid) return;
      const risk = computeRisk(result.manifest!);
      expect(risk).toEqual({ score: expected.score, grade: expected.grade, reasons: expected.reasons });
    });
  }
});
