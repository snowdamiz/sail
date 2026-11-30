import { EnvironmentId, ProjectId, SecretRequestError, ServerSettings } from "@t3tools/contracts";
import * as Schema from "effect/Schema";
import { Atom, AsyncResult } from "effect/reactivity";
import { describe, expect, it, vi } from "vite-plus/test";
import { userEvent } from "vite-plus/test/browser";
import { render } from "../../../test/render";

const state = vi.hoisted(() => ({
  saveCredential: vi.fn(),
  listCredentials: vi.fn(),
  updateSettings: vi.fn(),
  config: null as unknown,
  settings: null as unknown,
}));

vi.mock(import("../../state/session"), async (original) => ({
  ...(await original()),
  useEnvironmentScope: () => true,
}));

vi.mock(import("../../state/use-atom-command"), async (original) => ({
  ...(await original()),
  useAtomCommand: (command: unknown) => {
    if (
      typeof command === "object" &&
      command !== null &&
      "tag" in command &&
      command.tag === "secrets.listProjectCredentials"
    ) {
      return state.listCredentials;
    }
    return state.saveCredential;
  },
}));

vi.mock("../../state/server", async (original) => {
  const actual = await original<typeof import("../../state/server")>();
  return {
    ...actual,
    serverEnvironment: {
      ...actual.serverEnvironment,
      configValueAtom: () => state.config,
      listProjectCredentials: { tag: "secrets.listProjectCredentials" },
      saveProjectCredential: { tag: "secrets.saveProjectCredential" },
    },
  };
});

vi.mock("../../hooks/useSettings", async (original) => ({
  ...(await original<typeof import("../../hooks/useSettings")>()),
  useEnvironmentSettings: (_id: unknown, selector: (settings: unknown) => unknown) =>
    selector(state.settings),
  useUpdateEnvironmentSettings: () => state.updateSettings,
}));

import { ProjectCredentialBookmarksSettings } from "./ProjectCredentialBookmarksSettings";

const decodeSettings = Schema.decodeSync(ServerSettings);
const ENV_ID = EnvironmentId.make("fixture-env");
const PROJECT_ID = ProjectId.make("project-alpha");

function setupFixture() {
  window.localStorage.clear();
  state.saveCredential.mockReset().mockResolvedValue(
    AsyncResult.success({
      savedIds: ["cred1", "cred2"],
    }),
  );
  state.listCredentials.mockReset().mockResolvedValue(
    AsyncResult.success({
      credentials: [],
    }),
  );
  state.updateSettings.mockReset();

  state.settings = decodeSettings({
    secretProviders: {
      sail: {
        kind: "one_password",
        label: "sail",
        config: { serviceAccountToken: "ops_test_token" },
      },
    },
    projectCredentialBookmarks: {
      [PROJECT_ID]: {
        existingDb: {
          label: "DATABASE_URL",
          reference: { provider: "sail", reference: "op://vault/old/DATABASE_URL" },
          envVar: "DATABASE_URL",
          autoGrant: true,
        },
      },
    },
  });

  state.config = Atom.make({
    projectCredentialBookmarks: true,
    projectCredentialsSync: true,
    settings: state.settings,
  });
}

describe("ProjectCredentialBookmarksSettings bulk .env import", () => {
  it("imports selected variables from a .env file, masks values, skips blocked vars, and remembers vault", async () => {
    setupFixture();
    await using screen = await render(
      <ProjectCredentialBookmarksSettings environmentId={ENV_ID} projectId={PROJECT_ID} />,
    );

    await userEvent.click(screen.getByRole("button", { name: "Import .env" }));
    await userEvent.type(screen.getByRole("textbox", { name: "Vault name or ID" }), "Sail Prod");

    const fileInput = screen.container.querySelector<HTMLInputElement>('input[type="file"]');
    if (!fileInput) throw new Error("Expected file input");

    const dotenvContent = [
      "# App secrets",
      "DATABASE_URL=postgres://user:supersecret@db.local/app",
      "STRIPE_SECRET_KEY=sk_live_secret_value",
      "RESEND_API_KEY=re_secret_value",
      "EMPTY_VAR=",
      "PATH=/usr/bin",
    ].join("\n");

    const file = new File([dotenvContent], ".env.production", { type: "text/plain" });
    await userEvent.upload(fileInput, file);

    // Item name auto-populates from the uploaded file name.
    await expect
      .element(screen.getByRole("textbox", { name: "1Password item name" }))
      .toHaveValue(".env.production");

    // Raw secret values must never appear in rendered text.
    expect(screen.container.textContent).not.toContain("supersecret");
    expect(screen.container.textContent).not.toContain("sk_live_secret_value");
    expect(screen.container.textContent).toContain("3 of 3 selected");
    expect(screen.container.textContent).toContain("Updates existing");
    expect(screen.container.textContent).toContain("Blocked");
    expect(screen.container.textContent).toContain("Skipped 1 empty value");

    // Uncheck RESEND_API_KEY before submitting.
    await userEvent.click(screen.getByRole("checkbox", { name: "RESEND_API_KEY" }));
    await expect
      .element(screen.getByRole("button", { name: "Save 2 secrets to 1Password" }))
      .toBeEnabled();

    await userEvent.click(screen.getByRole("button", { name: "Save 2 secrets to 1Password" }));

    expect(state.saveCredential).toHaveBeenCalledExactlyOnceWith({
      environmentId: ENV_ID,
      input: {
        projectId: PROJECT_ID,
        provider: "sail",
        vault: "Sail Prod",
        label: ".env.production",
        fields: [
          {
            name: "DATABASE_URL",
            label: "DATABASE_URL",
            value: "postgres://user:supersecret@db.local/app",
            envVar: "DATABASE_URL",
          },
          {
            name: "STRIPE_SECRET_KEY",
            label: "STRIPE_SECRET_KEY",
            value: "sk_live_secret_value",
            envVar: "STRIPE_SECRET_KEY",
          },
        ],
        autoGrant: true,
      },
    });

    await expect
      .element(
        screen.getByText("Saved 2 secrets to 1Password and authorized them for this project."),
      )
      .toBeVisible();

    // Vault name persists across remounts.
    expect(window.localStorage.getItem("t3code:project-credential-vault:v1:fixture-env:sail")).toBe(
      "Sail Prod",
    );
  });

  it("supports pasting .env text directly and preserves state on save failure", async () => {
    setupFixture();
    state.saveCredential.mockResolvedValue(
      AsyncResult.fail(new SecretRequestError({ reason: "vault_save_unconfirmed" })),
    );

    await using screen = await render(
      <ProjectCredentialBookmarksSettings environmentId={ENV_ID} projectId={PROJECT_ID} />,
    );

    await userEvent.click(screen.getByRole("button", { name: "Import .env" }));
    await userEvent.type(screen.getByRole("textbox", { name: "Vault name or ID" }), "Engineering");

    const textarea = screen.getByRole("textbox", { name: ".env contents" });
    await userEvent.type(textarea, "OPENAI_API_KEY=sk-test-123");

    await expect
      .element(screen.getByRole("textbox", { name: "1Password item name" }))
      .toHaveValue(".env");
    await expect
      .element(screen.getByRole("button", { name: "Save 1 secret to 1Password" }))
      .toBeEnabled();

    await userEvent.click(screen.getByRole("button", { name: "Save 1 secret to 1Password" }));

    await expect.element(screen.getByRole("alert")).toBeVisible();
    // Pasted text is restored so the user can fix the vault name and retry without re-pasting.
    await expect.element(textarea).toHaveValue("OPENAI_API_KEY=sk-test-123");
  });
});
