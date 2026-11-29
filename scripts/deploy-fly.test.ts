// @effect-diagnostics nodeBuiltinImport:off - Runs the deployment script with stub executables in a temporary directory.
import * as NodeChildProcess from "node:child_process";
import * as NodeFS from "node:fs";
import * as NodeOS from "node:os";
import * as NodePath from "node:path";
import * as NodeURL from "node:url";

import { afterEach, beforeEach, describe, expect, it } from "vite-plus/test";

const deploy = NodeURL.fileURLToPath(new URL("../deploy/fly/deploy.sh", import.meta.url));
const origin = "https://example-sail.localtest.me:14443";
const machineId = "123abcd";
const volumeId = "vol_local1";

const fixture = `
import { randomBytes } from "node:crypto";
import { appendFileSync, existsSync, readFileSync, writeFileSync } from "node:fs";

const [tool, ...args] = process.argv.slice(2);
appendFileSync("calls", JSON.stringify([tool, ...args]) + "\\n");
const output = (value) => console.log(JSON.stringify(value));
const option = (name) => args[args.indexOf(name) + 1];
const environmentId = "sail-test-environment";
const expectedOrigin = process.env.TEST_PUBLIC_ORIGIN ?? "${origin}";
const readJson = (file) => (existsSync(file) ? JSON.parse(readFileSync(file, "utf8")) : {});
const readSecrets = () => readJson("secrets");

if (tool === "curl") {
  if (args.at(-1) === "https://api.github.com/repos/snowdamiz/sail/releases/latest") {
    output({ previous: { tag_name: "v0.0.1" }, tag_name: "v1.2.3" });
  } else if (args.at(-1) === expectedOrigin + "/.well-known/t3/environment") {
    output({
      nested: { environmentId },
      environmentId: process.env.TEST_ENVIRONMENT_ID ?? environmentId,
    });
  } else if (args.at(-1) === expectedOrigin + "/api/auth/session") {
    output({
      authenticated: false,
      auth: {
        policy: "remote-reachable",
        bootstrapMethods: ["one-time-token"],
        sessionMethods: ["browser-session-cookie"],
        sessionCookieName: "t3_session",
        ownerPassword: process.env.TEST_OWNER_PASSWORD_STATE ?? "unset",
      },
    });
  } else {
    process.exitCode = 97;
  }
} else if (tool === "gh") {
  switch (args.slice(0, 2).join(" ")) {
    case "auth status":
      process.exitCode = process.env.TEST_GH_SIGNED_OUT === "yes" ? 1 : 0;
      break;
    case "repo view":
      if (process.env.TEST_GH_REPO_VIEW_FAIL === "yes") {
        process.exitCode = 1;
      } else {
        console.log(process.env.TEST_GH_REPO ?? "octo/sail");
      }
      break;
    case "secret set": {
      const ghSecrets = readJson("gh-secrets");
      const name = args[2];
      const repo = option("--repo");
      ghSecrets[repo + ":" + name] = readFileSync(0, "utf8");
      writeFileSync("gh-secrets", JSON.stringify(ghSecrets));
      break;
    }
    case "variable set": {
      const ghVars = readJson("gh-vars");
      const name = args[2];
      const repo = option("--repo");
      ghVars[repo + ":" + name] = option("--body");
      writeFileSync("gh-vars", JSON.stringify(ghVars));
      break;
    }
    default:
      process.exitCode = 94;
  }
} else {
  switch (args.slice(0, 2).join(" ")) {
    case "auth whoami":
      process.exitCode = process.env.TEST_SIGNED_OUT === "yes" ? 1 : 0;
      break;
    case "apps list":
      if (existsSync("app")) {
        console.log(process.env.TEST_PADDED_QUIET === "yes" ? " example-sail \\n" : "example-sail");
      }
      break;
    case "apps create":
      writeFileSync("app", "", { flag: "wx" });
      break;
    case "volumes list":
      output(existsSync("volume") ? [JSON.parse(readFileSync("volume", "utf8"))] : []);
      break;
    case "volumes create":
      writeFileSync("volume", JSON.stringify({
        id: "${volumeId}",
        name: args[2],
        state: "created",
        region: option("--region"),
      }), { flag: "wx" });
      break;
    case "volumes snapshots":
      console.log("Snapshot requested.");
      break;
    case "tokens create":
      if (args[2] === "deploy") {
        console.log(process.env.TEST_DEPLOY_TOKEN ?? "FlyV1 fm2_test_deploy_token_secret");
      } else {
        process.exitCode = 93;
      }
      break;
    case "secrets list": {
      const secrets = readSecrets();
      const keyName = process.env.TEST_LEGACY_SECRET_KEYS === "yes" ? "Name" : "name";
      output(Object.keys(secrets).map((name) => ({ [keyName]: name, digest: "deadbeef" })));
      break;
    }
    case "secrets import": {
      const secrets = readSecrets();
      const input = readFileSync(0, "utf8");
      for (const rawLine of input.split(/\\r?\\n/)) {
        const line = rawLine.trim();
        if (!line) continue;
        const eq = line.indexOf("=");
        if (eq <= 0) {
          process.exitCode = 95;
          break;
        }
        secrets[line.slice(0, eq)] = line.slice(eq + 1);
      }
      writeFileSync("secrets", JSON.stringify(secrets));
      break;
    }
    case "status --app":
      if (process.env.TEST_STATUS_IPV6_APP_URL === "yes") {
        output({
          AppURL: "https://2a09:8280:1::229:8fa3:0",
          Hostname: "example-sail.fly.dev",
        });
      } else if (process.env.TEST_STATUS_UNEXPECTED_ORIGIN === "yes") {
        output({
          AppURL: "https://2a09:8280:1::229:8fa3:0",
          Hostname: "other-app.fly.dev",
        });
      } else {
        output({ AppURL: expectedOrigin, Hostname: "example-sail.localtest.me" });
      }
      break;
    case "machine list":
      if (process.env.TEST_TWO_MACHINES === "yes") {
        console.log(" ${machineId} \\n deadbeef1234 \\n");
      } else {
        console.log(process.env.TEST_PADDED_QUIET === "yes" ? " ${machineId} \\n" : "${machineId}");
      }
      break;
    case "ssh console": {
      const command = option("-C");
      if (option("--machine") !== "${machineId}" || option("--user") !== "sail") {
        process.exitCode = 98;
      } else if (command === "cat /data/sail/userdata/environment-id") {
        console.log(environmentId);
      } else if (command.startsWith("t3 auth pairing create --json --require-running ")) {
        const token = process.env.TEST_REPEAT_TOKEN === "yes"
          ? "repeated_fixture_credential"
          : randomBytes(24).toString("base64url");
        output({
          pairUrl: expectedOrigin + "/pair#token=" + token,
          ...(command.endsWith(" --qr") ? { qr: " ▀█\\n ▄█" } : {}),
        });
      } else {
        process.exitCode = 99;
      }
      break;
    }
    default:
      if (args[0] !== "deploy") process.exitCode = 96;
  }
}
`;

let directory: string;
beforeEach(() => {
  directory = NodeFS.mkdtempSync(NodePath.join(NodeOS.tmpdir(), "sail-deploy-fly-"));
  NodeFS.writeFileSync(NodePath.join(directory, "fixture.mjs"), fixture);
  for (const tool of ["flyctl", "curl", "gh"]) {
    const wrapper = NodePath.join(directory, tool);
    NodeFS.writeFileSync(wrapper, `#!/bin/sh\nexec "$SAIL_TEST_NODE" ./fixture.mjs ${tool} "$@"\n`);
    NodeFS.chmodSync(wrapper, 0o755);
  }
  NodeFS.writeFileSync(NodePath.join(directory, "calls"), "");
});
afterEach(() => NodeFS.rmSync(directory, { recursive: true, force: true }));

const calls = (): string[][] =>
  NodeFS.readFileSync(NodePath.join(directory, "calls"), "utf8")
    .split("\n")
    .filter(Boolean)
    .map((line) => JSON.parse(line));

const readJsonFile = (name: string): Record<string, string> => {
  const filePath = NodePath.join(directory, name);
  return NodeFS.existsSync(filePath)
    ? (JSON.parse(NodeFS.readFileSync(filePath, "utf8")) as Record<string, string>)
    : {};
};

const readStoredSecrets = (): Record<string, string> => readJsonFile("secrets");
const readGhSecrets = (): Record<string, string> => readJsonFile("gh-secrets");
const readGhVars = (): Record<string, string> => readJsonFile("gh-vars");

const run = (args: string[], overrides?: NodeJS.ProcessEnv) =>
  NodeChildProcess.spawnSync(deploy, ["--app", "example-sail", ...args], {
    cwd: directory,
    env: {
      PATH: [directory, "/usr/bin", "/bin"].join(NodePath.delimiter),
      SAIL_TEST_NODE: process.execPath,
      ...overrides,
    },
    encoding: "utf8",
  });

const mutations = () =>
  calls().filter(
    ([tool, action, subcommand]) =>
      tool === "flyctl" &&
      (action === "deploy" ||
        ((action === "apps" || action === "volumes") && subcommand === "create")),
  );
const secretImports = () =>
  calls().filter(
    ([tool, action, subcommand]) =>
      tool === "flyctl" && action === "secrets" && subcommand === "import",
  );
const mints = () => calls().filter((call) => call.at(-1)?.startsWith("t3 auth pairing create"));

function readTokens(output: string, expectedOrigin = origin) {
  const url = output.match(/^Sail URL: (https:\/\/\S+)$/m)?.[1];
  expect(url).toBe(expectedOrigin);
  const desktop = output.match(/^Desktop link: (sail:\/\/\S+)$/m)?.[1];
  const browser = output.match(/^Browser or phone link: (https:\/\/\S+)$/m)?.[1];
  const desktopUrl = desktop && new URL(desktop).searchParams.get("pairingUrl");
  const urls = [desktopUrl, browser];
  expect(urls.every((item) => item?.startsWith(`${expectedOrigin}/pair#token=`))).toBe(true);
  expect(output.includes(" ▀█\n ▄█")).toBe(true);
  return urls.map((item) => item?.split("#token=")[1]);
}

describe("deploy/fly/deploy.sh", () => {
  it("creates the app and volume once, stages an initial password once, and mints fresh links on both runs", () => {
    const first = run(["--image", "sail-server:test", "--region", "ord"]);
    expect(first.status, first.stderr).toBe(0);
    const firstTokens = readTokens(first.stdout);
    const initialPassword = first.stdout.match(/^Initial password: (\S+)$/m)?.[1];
    expect(initialPassword).toMatch(/^[0-9a-f]{8}-[0-9a-f]{8}-[0-9a-f]{8}-[0-9a-f]{8}$/);
    expect(readStoredSecrets().SAIL_INITIAL_OWNER_PASSWORD).toBe(initialPassword);
    expect(secretImports()).toEqual([
      ["flyctl", "secrets", "import", "--app", "example-sail", "--stage"],
    ]);
    expect(mutations().map((call) => call.slice(1, 3))).toEqual([
      ["apps", "create"],
      ["volumes", "create"],
      ["deploy", expect.any(String)],
    ]);

    const second = run(["--image", "sail-server:test"]);
    expect(second.status, second.stderr).toBe(0);
    expect(second.stdout).not.toContain("Initial password:");
    expect(secretImports()).toHaveLength(1);
    const tokens = [...firstTokens, ...readTokens(second.stdout)];
    expect(tokens.every((token) => Boolean(token))).toBe(true);
    expect(new Set(tokens).size).toBe(4);
    expect(mutations().slice(3)).toEqual([
      expect.arrayContaining(["deploy", "--primary-region", "ord", "--ha=false", "--local-only"]),
    ]);
    expect(mints()).toHaveLength(4);
  });

  it("handles Fly CLI v0.5+ padded --quiet output and IPv6 AppURL with Hostname fallback", () => {
    NodeFS.writeFileSync(NodePath.join(directory, "app"), "");
    NodeFS.writeFileSync(
      NodePath.join(directory, "volume"),
      JSON.stringify({ id: volumeId, name: "sail_data", state: "created", region: "iad" }),
    );
    const flyOrigin = "https://example-sail.fly.dev";

    const upgrade = run(["--image", "sail-server:test"], {
      TEST_PADDED_QUIET: "yes",
      TEST_STATUS_IPV6_APP_URL: "yes",
      TEST_PUBLIC_ORIGIN: flyOrigin,
      TEST_OWNER_PASSWORD_STATE: "configured",
    });
    expect(upgrade.status, upgrade.stderr).toBe(0);
    expect(new Set(readTokens(upgrade.stdout, flyOrigin)).size).toBe(2);
    expect(upgrade.stdout).not.toContain("Initial password:");
    expect(secretImports()).toHaveLength(0);
    expect(mutations().map((call) => call.slice(1, 3))).toEqual([["deploy", expect.any(String)]]);

    const unexpectedOrigin = run(["--pair"], {
      TEST_PADDED_QUIET: "yes",
      TEST_STATUS_UNEXPECTED_ORIGIN: "yes",
    });
    expect(unexpectedOrigin.status).toBe(1);
    expect(unexpectedOrigin.stderr).toContain("expected HTTPS origin");

    const twoMachines = run(["--pair"], {
      TEST_STATUS_IPV6_APP_URL: "yes",
      TEST_PUBLIC_ORIGIN: flyOrigin,
      TEST_TWO_MACHINES: "yes",
    });
    expect(twoMachines.status).toBe(1);
    expect(twoMachines.stderr).toContain("Expected exactly one Sail Machine");
  });

  it("stages a custom password from --password-file without printing it", () => {
    const passwordFile = NodePath.join(directory, "owner-password.txt");
    const customPassword = "my-custom-sail-password-12345";
    NodeFS.writeFileSync(passwordFile, `${customPassword}\n`);

    const result = run(["--image", "sail-server:test", "--password-file", passwordFile]);
    expect(result.status, result.stderr).toBe(0);
    readTokens(result.stdout);
    expect(result.stdout).not.toContain("Initial password:");
    expect(result.stdout).not.toContain(customPassword);
    expect(result.stderr).not.toContain(customPassword);
    expect(readStoredSecrets().SAIL_INITIAL_OWNER_PASSWORD).toBe(customPassword);
    expect(secretImports()).toHaveLength(1);
  });

  it("rejects short or multi-line --password-file before contacting Fly", () => {
    const shortFile = NodePath.join(directory, "short.txt");
    NodeFS.writeFileSync(shortFile, "too-short\n");
    const shortResult = run(["--image", "sail-server:test", "--password-file", shortFile]);
    expect(shortResult.status).toBe(1);
    expect(shortResult.stderr).toContain("15-256 characters");
    expect(calls()).toEqual([]);

    const multiLineFile = NodePath.join(directory, "multi.txt");
    NodeFS.writeFileSync(multiLineFile, "first-valid-password-line\nsecond-line\n");
    const multiResult = run(["--image", "sail-server:test", "--password-file", multiLineFile]);
    expect(multiResult.status).toBe(1);
    expect(multiResult.stderr).toContain("single line");
    expect(calls()).toEqual([]);
  });

  it("skips generating a password when upgrading an existing server with a configured password or legacy secret key", () => {
    NodeFS.writeFileSync(NodePath.join(directory, "app"), "");
    NodeFS.writeFileSync(
      NodePath.join(directory, "volume"),
      JSON.stringify({ id: volumeId, name: "sail_data", state: "created", region: "iad" }),
    );

    const configuredUpgrade = run(["--image", "sail-server:test"], {
      TEST_OWNER_PASSWORD_STATE: "configured",
    });
    expect(configuredUpgrade.status, configuredUpgrade.stderr).toBe(0);
    expect(configuredUpgrade.stdout).not.toContain("Initial password:");
    expect(secretImports()).toHaveLength(0);

    const unsetUpgrade = run(["--image", "sail-server:test"], {
      TEST_OWNER_PASSWORD_STATE: "unset",
    });
    expect(unsetUpgrade.status, unsetUpgrade.stderr).toBe(0);
    expect(unsetUpgrade.stdout).toMatch(/^Initial password: \S+$/m);
    expect(secretImports()).toHaveLength(1);

    const legacyListUpgrade = run(["--image", "sail-server:test"], {
      TEST_LEGACY_SECRET_KEYS: "yes",
    });
    expect(legacyListUpgrade.status, legacyListUpgrade.stderr).toBe(0);
    expect(legacyListUpgrade.stdout).not.toContain("Initial password:");
    expect(secretImports()).toHaveLength(1);
  });

  it("keeps pairing and snapshots separate from deployment", () => {
    expect(run(["--image", "sail-server:test"]).status).toBe(0);
    const pair = run(["--pair"]);
    expect(pair.status, pair.stderr).toBe(0);
    expect(pair.stdout).not.toContain("Initial password:");
    expect(new Set(readTokens(pair.stdout)).size).toBe(2);

    const snapshot = run(["--snapshot"]);
    expect(snapshot.status, snapshot.stderr).toBe(0);
    expect(snapshot.stdout).toBe("Snapshot requested.\n");
    expect(calls()).toContainEqual([
      "flyctl",
      "volumes",
      "snapshots",
      "create",
      volumeId,
      "--app",
      "example-sail",
    ]);
    expect(mutations()).toHaveLength(3);
    expect(mints()).toHaveLength(4);
  });

  it("configures GitHub Actions release CI via --setup-ci without leaking the deploy token", () => {
    NodeFS.writeFileSync(NodePath.join(directory, "app"), "");
    NodeFS.writeFileSync(
      NodePath.join(directory, "volume"),
      JSON.stringify({ id: volumeId, name: "sail_data", state: "created", region: "iad" }),
    );

    const result = run(["--setup-ci"], {
      TEST_GH_REPO: "alice/sail-fork",
      TEST_DEPLOY_TOKEN: "FlyV1 fm2_super_secret_token_value",
    });
    expect(result.status, result.stderr).toBe(0);
    expect(result.stdout).toContain("alice/sail-fork");
    expect(result.stdout).toContain("SAIL_FLY_APP=example-sail");
    expect(result.stdout).not.toContain("fm2_super_secret_token_value");
    expect(result.stderr).not.toContain("fm2_super_secret_token_value");
    expect(readGhSecrets()["alice/sail-fork:FLY_API_TOKEN"]).toBe(
      "FlyV1 fm2_super_secret_token_value",
    );
    expect(readGhVars()["alice/sail-fork:SAIL_FLY_APP"]).toBe("example-sail");
    expect(calls()).toContainEqual([
      "flyctl",
      "tokens",
      "create",
      "deploy",
      "--app",
      "example-sail",
      "--name",
      "github-actions-sail-release",
    ]);
    expect(mutations()).toHaveLength(0);
    expect(mints()).toHaveLength(0);
  });

  it("accepts an explicit --repo with --setup-ci and validates prerequisites before minting tokens", () => {
    const repoWithoutSetupCi = run(["--repo", "alice/sail-fork"]);
    expect(repoWithoutSetupCi.status).toBe(1);
    expect(repoWithoutSetupCi.stderr).toContain("--repo applies only to --setup-ci");
    expect(calls()).toEqual([]);

    const signedOutGh = run(["--setup-ci", "--repo", "alice/sail-fork"], {
      TEST_GH_SIGNED_OUT: "yes",
    });
    expect(signedOutGh.status).toBe(1);
    expect(signedOutGh.stderr).toContain("Run gh auth login");

    const missingApp = run(["--setup-ci", "--repo", "alice/sail-fork"]);
    expect(missingApp.status).toBe(1);
    expect(missingApp.stderr).toContain("Fly app example-sail does not exist");

    NodeFS.writeFileSync(NodePath.join(directory, "app"), "");
    const missingVolume = run(["--setup-ci", "--repo", "alice/sail-fork"]);
    expect(missingVolume.status).toBe(1);
    expect(missingVolume.stderr).toContain("No sail_data volume exists for example-sail");

    NodeFS.writeFileSync(
      NodePath.join(directory, "volume"),
      JSON.stringify({ id: volumeId, name: "sail_data", state: "created", region: "ord" }),
    );
    const explicitRepo = run(["--setup-ci", "--repo", "alice/sail-fork"], {
      TEST_GH_REPO_VIEW_FAIL: "yes",
    });
    expect(explicitRepo.status, explicitRepo.stderr).toBe(0);
    expect(readGhVars()["alice/sail-fork:SAIL_FLY_APP"]).toBe("example-sail");
    expect(readGhSecrets()["alice/sail-fork:FLY_API_TOKEN"]).toBe(
      "FlyV1 fm2_test_deploy_token_secret",
    );
  });

  it.each([
    { args: [] },
    { args: ["--build"] },
    { args: ["--pair"] },
    { args: ["--snapshot"] },
    { args: ["--setup-ci"] },
    { args: ["--setup-ci", "--repo", "alice/sail-fork"] },
  ])("makes no external calls for --dry-run $args", ({ args }) => {
    const result = run(["--dry-run", ...args]);
    expect(result.status, result.stderr).toBe(0);
    expect(result.stdout).toMatch(/^Would /);
    expect(calls()).toEqual([]);
  });

  it("does not mint or print links if the public and Machine environment IDs differ", () => {
    const result = run(["--pair"], { TEST_ENVIRONMENT_ID: "another-environment" });
    expect(result.status).toBe(1);
    expect(result.stderr).toContain("Public environment ID differs");
    expect(result.stdout).toBe("");
    expect(mints()).toHaveLength(0);
    expect(mutations()).toHaveLength(0);
  });

  it("rejects duplicate tokens before printing either link", () => {
    const result = run(["--pair"], { TEST_REPEAT_TOKEN: "yes" });
    expect(result.status).toBe(1);
    expect(result.stderr).toContain("same token twice");
    expect(result.stdout).toBe("");
    expect(result.stderr.includes("repeated_fixture_credential")).toBe(false);
  });

  it("requires the existing volume's region before redeploying", () => {
    expect(run(["--image", "sail-server:test", "--region", "ord"]).status).toBe(0);
    const result = run(["--image", "sail-server:test", "--region", "iad"]);
    expect(result.status).toBe(1);
    expect(result.stderr).toContain("The existing volume is in ord");
    expect(mutations()).toHaveLength(3);
    expect(mints()).toHaveLength(2);
  });

  it("maps a published GitHub release to the corresponding GHCR image tag", () => {
    const result = run([]);
    expect(result.status, result.stderr).toBe(0);
    expect(mutations().at(-1)).toEqual(
      expect.arrayContaining(["--image", "ghcr.io/snowdamiz/sail-server:1.2.3"]),
    );
  });

  it("uses Fly's remote builder for --build", () => {
    const result = run(["--build"]);
    expect(result.status, result.stderr).toBe(0);
    const deploy = mutations().at(-1);
    expect(deploy).toEqual(expect.arrayContaining(["--remote-only", "--dockerfile"]));
    expect(deploy).not.toContain("--image");
  });

  it("stops for Fly login before any mutation", () => {
    const result = run([], { TEST_SIGNED_OUT: "yes" });
    expect(result.status).toBe(1);
    expect(result.stderr).toContain("Run fly auth login");
    expect(calls()).toEqual([["flyctl", "auth", "whoami"]]);
  });
});
