import { describe, expect, test } from "bun:test";
import fs from "node:fs";
import path from "node:path";

const ROOT = path.resolve(import.meta.dir, "..");
const PUBLIC_PROTOCOL_REPO = "https://github.com/orpia-labs/orca-sync-protocol.git";

function readRepoFile(relPath: string): string {
  return fs.readFileSync(path.join(ROOT, relPath), "utf8").replaceAll("\r\n", "\n");
}

describe("public CI and dependency pinning", () => {
  test("workflows_do_not_require_private_pia_engine_access", () => {
    const ci = readRepoFile(".github/workflows/ci.yml");
    const release = readRepoFile(".github/workflows/release.yml");

    for (const [name, yaml] of [
      [".github/workflows/ci.yml", ci],
      [".github/workflows/release.yml", release],
    ] as const) {
      expect(yaml, `${name} must not use pull_request_target`).not.toContain("pull_request_target");
      expect(yaml, `${name} must not reference PIA_ENGINE_READ_TOKEN`).not.toContain(
        "PIA_ENGINE_READ_TOKEN",
      );
      expect(yaml, `${name} must not reference wignn/pia-engine`).not.toContain(
        "wignn/pia-engine",
      );
    }

    expect(ci, "ci.yml must reference zero secrets so fork PRs run safely").not.toContain(
      "secrets.",
    );
    expect(ci).toContain("scripts/workflow-security.test.ts");
  });

  test("cargo_manifests_pin_public_orca_sync_protocol_without_private_deps", () => {
    const rootCargo = readRepoFile("Cargo.toml");
    const coreCargo = readRepoFile("crates/orca-core/Cargo.toml");
    const appCargo = readRepoFile("crates/orca-app/Cargo.toml");

    expect(rootCargo).not.toContain("crates/orca-sync-protocol");
    expect(rootCargo).not.toContain("crates/orca-sync-server");

    for (const [fileName, content] of [
      ["Cargo.toml", rootCargo],
      ["crates/orca-core/Cargo.toml", coreCargo],
      ["crates/orca-app/Cargo.toml", appCargo],
    ] as const) {
      expect(content, `${fileName} must not reference wignn/pia-engine`).not.toContain(
        "wignn/pia-engine",
      );
      expect(content, `${fileName} must not depend on orca-sync-server`).not.toContain(
        "orca-sync-server",
      );
      expect(content, `${fileName} must not use local ../orca-sync-* path`).not.toMatch(
        /\.\.\/orca-sync-/,
      );
    }

    const pinPattern = new RegExp(
      `orca-sync-protocol\\s*=\\s*\\{\\s*git\\s*=\\s*"${PUBLIC_PROTOCOL_REPO.replaceAll(".", "\\.")}"\\s*,\\s*rev\\s*=\\s*"([0-9a-f]{40})"\\s*\\}`,
    );
    expect(
      pinPattern.test(coreCargo),
      "crates/orca-core/Cargo.toml must pin public orca-sync-protocol to a 40-hex commit SHA",
    ).toBe(true);
    expect(
      pinPattern.test(appCargo),
      "crates/orca-app/Cargo.toml must pin public orca-sync-protocol to a 40-hex commit SHA",
    ).toBe(true);
  });

  test("release_workflow_never_pushes_directly_to_protected_main", () => {
    const release = readRepoFile(".github/workflows/release.yml");

    expect(release).not.toContain("git push origin HEAD:main");
    expect(release).toContain('BUMP_MODE="manifest"');
  });
});
