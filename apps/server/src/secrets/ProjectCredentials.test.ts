import * as NodeCrypto from "@effect/platform-node/NodeCrypto";
import * as NodeServices from "@effect/platform-node/NodeServices";
import { assert, describe, it } from "@effect/vitest";
import {
  ProjectCredentialEnvVar,
  ProjectId,
  SecretProviderId,
  SecretProviderKind,
  type SecretProviderConfig,
  SecretProviderSlug,
} from "@t3tools/contracts";
import { defineSecretProviderDriver } from "@t3tools/secret-provider-core/server/driver";
import * as SecretResolver from "@t3tools/secret-provider-core/server/SecretResolver";
import { defineSecretProvider } from "@t3tools/secret-provider-core/shared/definition";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Option from "effect/Option";
import * as Schema from "effect/Schema";

import * as ServerSecretStore from "../auth/ServerSecretStore.ts";
import { ServerSettingsService } from "../serverSettings.ts";
import * as ProjectCredentials from "./ProjectCredentials.ts";

const FAKE_KIND = SecretProviderKind.make("fake");
const vaultId = SecretProviderId.make("vault");
const projectId = ProjectId.make("project-alpha");
const otherProjectId = ProjectId.make("project-beta");

function makeHarness(options?: {
  readonly secretProviders?: Record<string, SecretProviderConfig>;
  readonly initialBookmarks?: Record<
    string,
    Record<
      string,
      {
        readonly label: string;
        readonly reference: { readonly provider: SecretProviderId; readonly reference: string };
        readonly envVar?: ProjectCredentialEnvVar;
        readonly autoGrant?: boolean;
      }
    >
  >;
  readonly vaultValues?: ReadonlyArray<readonly [string, string]>;
}) {
  const secretStoreData = new Map<string, Uint8Array>();
  const vaultValues = new Map<string, string>(options?.vaultValues ?? []);
  let createdItems = 0;

  const driver = defineSecretProviderDriver({
    kind: FAKE_KIND,
    definition: defineSecretProvider({
      kind: FAKE_KIND,
      label: "Fake 1Password",
      configSchema: Schema.Struct({}),
      isReference: (ref) => ref.startsWith("fake://"),
      referencePlaceholder: "fake://vault/item/field",
      invalidReferenceMessage: "Use fake:// reference.",
    }),
    saveItem: (_config, input) =>
      Effect.sync(() => {
        createdItems += 1;
        const ref = `fake://${input.vault}/${createdItems}/password`;
        vaultValues.set(ref, input.value);
        return ref;
      }),
    saveFields: (_config, input) =>
      Effect.sync(() => {
        createdItems += 1;
        return Object.fromEntries(
          input.fields.map((field) => {
            const ref = `fake://${input.vault}/${createdItems}/${field.id}`;
            vaultValues.set(ref, field.value);
            return [field.id, ref] as const;
          }),
        );
      }),
    read: (_config, references) => Effect.sync(() => references.map((ref) => vaultValues.get(ref))),
  });

  const secretStoreLayer = Layer.succeed(
    ServerSecretStore.ServerSecretStore,
    ServerSecretStore.ServerSecretStore.of({
      get: (name) => Effect.sync(() => Option.fromNullishOr(secretStoreData.get(name))),
      set: (name, value) =>
        Effect.sync(() => {
          secretStoreData.set(name, value);
        }),
      create: (name, value) =>
        Effect.sync(() => {
          if (secretStoreData.has(name)) return false;
          secretStoreData.set(name, value);
          return true;
        }),
      getOrCreateRandom: (name, bytes) =>
        Effect.sync(() => {
          const existing = secretStoreData.get(name);
          if (existing !== undefined) return existing;
          const next = new Uint8Array(bytes);
          secretStoreData.set(name, next);
          return next;
        }),
      remove: (name) =>
        Effect.sync(() => {
          secretStoreData.delete(name);
        }),
    }),
  );

  const settingsLayer = ServerSettingsService.layerTest({
    secretProviders: options?.secretProviders ?? {
      [vaultId]: { kind: FAKE_KIND, label: "Vault", config: {} },
    },
    projectCredentialBookmarks: options?.initialBookmarks ?? {},
  });

  const resolverLayer = SecretResolver.layer({
    drivers: [driver],
    secretProviders: Effect.succeed({
      [vaultId]: { kind: FAKE_KIND, label: "Vault", config: {} },
    }),
  });

  const baseLayer = Layer.mergeAll(secretStoreLayer, settingsLayer, resolverLayer).pipe(
    Layer.provideMerge(Layer.merge(NodeCrypto.layer, NodeServices.layer)),
  );
  const layer = ProjectCredentials.layer.pipe(Layer.provideMerge(baseLayer));

  return { layer, secretStoreData, vaultValues };
}

describe("ProjectCredentials", () => {
  it.effect(
    "resolves auto-granted local bookmarks to env vars, skips autoGrant=false, and blocks unsafe env vars",
    () => {
      const harness = makeHarness({
        initialBookmarks: {
          [projectId]: {
            awsKey: {
              label: "AWS Access Key ID",
              reference: { provider: vaultId, reference: "fake://dev/aws/key" },
              envVar: ProjectCredentialEnvVar.make("AWS_ACCESS_KEY_ID"),
              autoGrant: true,
            },
            awsSecret: {
              label: "AWS Secret Access Key",
              reference: { provider: vaultId, reference: "fake://dev/aws/secret" },
              envVar: ProjectCredentialEnvVar.make("AWS_SECRET_ACCESS_KEY"),
            },
            manualOnly: {
              label: "Manual Token",
              reference: { provider: vaultId, reference: "fake://dev/manual/token" },
              envVar: ProjectCredentialEnvVar.make("MANUAL_TOKEN"),
              autoGrant: false,
            },
            unsafePath: {
              label: "Unsafe PATH override",
              reference: { provider: vaultId, reference: "fake://dev/unsafe/path" },
              envVar: ProjectCredentialEnvVar.make("PATH"),
              autoGrant: true,
            },
            unsafeSail: {
              label: "Unsafe SAIL override",
              reference: { provider: vaultId, reference: "fake://dev/unsafe/sail" },
              envVar: ProjectCredentialEnvVar.make("SAIL_HOME"),
              autoGrant: true,
            },
          },
        },
        vaultValues: [
          ["fake://dev/aws/key", "AKIAEXAMPLE123"],
          ["fake://dev/aws/secret", "secret-key-xyz"],
          ["fake://dev/manual/token", "should-not-auto-inject"],
          ["fake://dev/unsafe/path", "/evil/bin"],
          ["fake://dev/unsafe/sail", "/evil/home"],
        ],
      });

      return Effect.gen(function* () {
        const service = yield* ProjectCredentials.ProjectCredentials;
        const env = yield* service.resolveEnvForProject(projectId);
        assert.deepStrictEqual(env, {
          AWS_ACCESS_KEY_ID: "AKIAEXAMPLE123",
          AWS_SECRET_ACCESS_KEY: "secret-key-xyz",
        });

        const otherEnv = yield* service.resolveEnvForProject(otherProjectId);
        assert.deepStrictEqual(otherEnv, {});
      }).pipe(Effect.provide(harness.layer));
    },
  );

  it.effect(
    "matches single-value and multi-field secret requests unambiguously and rejects ambiguous or partial matches",
    () => {
      const harness = makeHarness({
        initialBookmarks: {
          [projectId]: {
            awsKey: {
              label: "AWS Access Key ID",
              reference: { provider: vaultId, reference: "fake://dev/aws/key" },
              envVar: ProjectCredentialEnvVar.make("AWS_ACCESS_KEY_ID"),
            },
            awsSecret: {
              label: "AWS Secret Access Key",
              reference: { provider: vaultId, reference: "fake://dev/aws/secret" },
              envVar: ProjectCredentialEnvVar.make("AWS_SECRET_ACCESS_KEY"),
            },
            dup1: {
              label: "Stripe Key",
              reference: { provider: vaultId, reference: "fake://dev/stripe/1" },
            },
            dup2: {
              label: "Stripe Key",
              reference: { provider: vaultId, reference: "fake://dev/stripe/2" },
            },
          },
        },
        vaultValues: [
          ["fake://dev/aws/key", "AKIA111"],
          ["fake://dev/aws/secret", "SECRET222"],
          ["fake://dev/stripe/1", "sk_1"],
          ["fake://dev/stripe/2", "sk_2"],
        ],
      });

      return Effect.gen(function* () {
        const service = yield* ProjectCredentials.ProjectCredentials;

        // Multi-field AWS match
        const multi = yield* service.matchSecretRequest(projectId, {
          label: "AWS credentials",
          fields: [
            { name: "AWS_ACCESS_KEY_ID", label: "Access Key ID" },
            { name: "AWS_SECRET_ACCESS_KEY", label: "Secret Access Key" },
          ],
        });
        assert.isDefined(multi);
        if (multi !== undefined) {
          assert.equal(multi.kind, "fields");
          if (multi.kind === "fields") {
            assert.deepStrictEqual(multi.values, {
              AWS_ACCESS_KEY_ID: "AKIA111",
              AWS_SECRET_ACCESS_KEY: "SECRET222",
            });
          }
        }

        // Partial multi-field match returns undefined
        const partial = yield* service.matchSecretRequest(projectId, {
          label: "AWS + region",
          fields: [
            { name: "AWS_ACCESS_KEY_ID", label: "Access Key ID" },
            { name: "AWS_SESSION_TOKEN", label: "Session Token" },
          ],
        });
        assert.isUndefined(partial);

        // Single-value exact envVar match
        const single = yield* service.matchSecretRequest(projectId, {
          label: "AWS_ACCESS_KEY_ID",
        });
        assert.isDefined(single);
        if (single !== undefined && single.kind === "single") {
          assert.equal(single.value, "AKIA111");
        }

        // Ambiguous label match returns undefined
        const ambiguous = yield* service.matchSecretRequest(projectId, {
          label: "Stripe Key",
        });
        assert.isUndefined(ambiguous);
      }).pipe(Effect.provide(harness.layer));
    },
  );

  it.effect(
    "stores synced Boat credentials scoped per project, exposes metadata only via listForProject, and revokes cleanly on empty sync",
    () => {
      const harness = makeHarness();
      return Effect.gen(function* () {
        const service = yield* ProjectCredentials.ProjectCredentials;
        const synced = yield* service.syncForProject({
          projectId,
          credentials: [
            {
              id: SecretProviderSlug.make("cred-aws-key"),
              label: "AWS Access Key ID",
              value: "AKIA_SYNCED",
              envVar: ProjectCredentialEnvVar.make("AWS_ACCESS_KEY_ID"),
              autoGrant: true,
            },
            {
              id: SecretProviderSlug.make("cred-aws-secret"),
              label: "AWS Secret Access Key",
              value: "SECRET_SYNCED",
              envVar: ProjectCredentialEnvVar.make("AWS_SECRET_ACCESS_KEY"),
              autoGrant: true,
            },
          ],
        });
        assert.equal(synced.syncedCount, 2);
        assert.equal(harness.secretStoreData.size, 1);

        // Metadata listing never exposes secret values
        const listed = yield* service.listForProject(projectId);
        assert.equal(listed.credentials.length, 2);
        assert.isFalse(JSON.stringify(listed).includes("AKIA_SYNCED"));
        assert.isFalse(JSON.stringify(listed).includes("SECRET_SYNCED"));
        assert.equal(listed.credentials[0]?.source, "synced");

        // Synced credentials inject env vars on the Boat without local 1Password
        const env = yield* service.resolveEnvForProject(projectId);
        assert.deepStrictEqual(env, {
          AWS_ACCESS_KEY_ID: "AKIA_SYNCED",
          AWS_SECRET_ACCESS_KEY: "SECRET_SYNCED",
        });

        // Other projects on the same Boat cannot see project-alpha's credentials
        assert.deepStrictEqual(yield* service.resolveEnvForProject(otherProjectId), {});

        // Empty sync revokes and removes the secret store entry completely
        const revoked = yield* service.syncForProject({ projectId, credentials: [] });
        assert.equal(revoked.syncedCount, 0);
        assert.equal(harness.secretStoreData.size, 0);
        assert.deepStrictEqual(yield* service.resolveEnvForProject(projectId), {});
        assert.deepStrictEqual((yield* service.listForProject(projectId)).credentials, []);
      }).pipe(Effect.provide(harness.layer));
    },
  );

  it.effect(
    "saveToProject saves multi-field secrets to 1Password and authorizes them on the project",
    () => {
      const harness = makeHarness();
      return Effect.gen(function* () {
        const service = yield* ProjectCredentials.ProjectCredentials;
        const result = yield* service.saveToProject({
          projectId,
          provider: vaultId,
          vault: "Engineering",
          label: "AWS Prod",
          fields: [
            {
              name: "AWS_ACCESS_KEY_ID",
              label: "Access Key ID",
              value: "AKIA_NEW",
              envVar: ProjectCredentialEnvVar.make("AWS_ACCESS_KEY_ID"),
            },
            {
              name: "AWS_SECRET_ACCESS_KEY",
              label: "Secret Access Key",
              value: "SECRET_NEW",
              envVar: ProjectCredentialEnvVar.make("AWS_SECRET_ACCESS_KEY"),
            },
          ],
          autoGrant: true,
        });
        assert.equal(result.savedIds.length, 2);

        const env = yield* service.resolveEnvForProject(projectId);
        assert.deepStrictEqual(env, {
          AWS_ACCESS_KEY_ID: "AKIA_NEW",
          AWS_SECRET_ACCESS_KEY: "SECRET_NEW",
        });

        const boatPayload = yield* service.resolveForBoatSync(projectId);
        assert.isTrue(boatPayload.hasConfiguredBookmarks);
        assert.equal(boatPayload.credentials.length, 2);
      }).pipe(Effect.provide(harness.layer));
    },
  );

  it.effect(
    "exports only portable service-account 1Password providers and imports them into another host",
    () => {
      const sourceHarness = makeHarness({
        secretProviders: {
          [SecretProviderId.make("shared-1p")]: {
            kind: SecretProviderKind.make("one_password"),
            label: "Shared 1Password",
            config: { serviceAccountToken: "ops_portable_token_123" },
          },
          [SecretProviderId.make("local-cli")]: {
            kind: SecretProviderKind.make("one_password"),
            label: "Local CLI",
            config: { account: "my.1password.com" },
          },
        },
        initialBookmarks: {
          [projectId]: {
            sharedCred: {
              label: "Stripe Key",
              reference: {
                provider: SecretProviderId.make("shared-1p"),
                reference: "op://Dev/Stripe/key",
              },
              envVar: ProjectCredentialEnvVar.make("STRIPE_KEY"),
            },
            cliCred: {
              label: "Local Only",
              reference: {
                provider: SecretProviderId.make("local-cli"),
                reference: "op://Dev/Local/key",
              },
            },
          },
        },
      });
      const targetHarness = makeHarness({
        secretProviders: {
          [SecretProviderId.make("target-cli")]: {
            kind: SecretProviderKind.make("one_password"),
            label: "Target CLI",
            config: { account: "target.1password.com" },
          },
        },
      });

      return Effect.gen(function* () {
        const exported = yield* Effect.gen(function* () {
          const sourceService = yield* ProjectCredentials.ProjectCredentials;
          return yield* sourceService.exportPortableProviders;
        }).pipe(Effect.provide(sourceHarness.layer));

        assert.deepStrictEqual(exported.providers, [
          {
            id: SecretProviderId.make("shared-1p"),
            kind: "one_password",
            label: "Shared 1Password",
            serviceAccountToken: "ops_portable_token_123",
          },
        ]);
        assert.equal(exported.projectCredentials.length, 1);
        assert.deepStrictEqual(Object.keys(exported.projectCredentials[0]?.bookmarks ?? {}), [
          "sharedCred",
        ]);

        const imported = yield* Effect.gen(function* () {
          const targetService = yield* ProjectCredentials.ProjectCredentials;
          const result = yield* targetService.importPortableProviders({
            providers: exported.providers,
            projectCredentials: exported.projectCredentials,
            repoCredentials: {
              "github.com/acme/app": exported.projectCredentials[0]!.bookmarks,
            },
          });
          const settings = yield* ServerSettingsService;
          const current = yield* settings.getSettings;
          return { result, current };
        }).pipe(Effect.provide(targetHarness.layer));

        assert.equal(imported.result.importedProviders, 1);
        assert.equal(
          imported.current.secretProviders[SecretProviderId.make("shared-1p")]?.label,
          "Shared 1Password",
        );
        assert.deepStrictEqual(
          imported.current.secretProviders[SecretProviderId.make("shared-1p")]?.config,
          { serviceAccountToken: "ops_portable_token_123" },
        );
        assert.isDefined(
          imported.current.repoCredentialBookmarks["github.com/acme/app"]?.sharedCred,
        );

        // Removing portable provider removes only portable ones, leaving local CLI providers intact.
        const afterRemove = yield* Effect.gen(function* () {
          const targetService = yield* ProjectCredentials.ProjectCredentials;
          yield* targetService.importPortableProviders({
            providers: [],
            projectCredentials: [],
            repoCredentials: {},
            removeProviderIds: [
              SecretProviderId.make("shared-1p"),
              SecretProviderId.make("target-cli"),
            ],
          });
          const settings = yield* ServerSettingsService;
          return yield* settings.getSettings;
        }).pipe(Effect.provide(targetHarness.layer));

        assert.isUndefined(afterRemove.secretProviders[SecretProviderId.make("shared-1p")]);
        assert.isDefined(afterRemove.secretProviders[SecretProviderId.make("target-cli")]);
        assert.deepStrictEqual(afterRemove.repoCredentialBookmarks, {});
      });
    },
  );

  it.effect(
    "saveToProject replaces existing bookmarks with the same envVar while preserving unrelated ones",
    () => {
      const harness = makeHarness({
        initialBookmarks: {
          [projectId]: {
            existingDb: {
              label: "DATABASE_URL",
              reference: { provider: vaultId, reference: "fake://dev/old/DATABASE_URL" },
              envVar: ProjectCredentialEnvVar.make("DATABASE_URL"),
              autoGrant: true,
            },
            existingOther: {
              label: "RESEND_API_KEY",
              reference: { provider: vaultId, reference: "fake://dev/old/RESEND_API_KEY" },
              envVar: ProjectCredentialEnvVar.make("RESEND_API_KEY"),
              autoGrant: true,
            },
          },
        },
        vaultValues: [
          ["fake://dev/old/DATABASE_URL", "postgres://old"],
          ["fake://dev/old/RESEND_API_KEY", "re_keep_me"],
        ],
      });

      return Effect.gen(function* () {
        const service = yield* ProjectCredentials.ProjectCredentials;
        const settings = yield* ServerSettingsService;
        const saved = yield* service.saveToProject({
          projectId,
          provider: vaultId,
          vault: "Engineering",
          label: ".env.production",
          fields: [
            {
              name: "DATABASE_URL",
              label: "DATABASE_URL",
              value: "postgres://new",
              envVar: ProjectCredentialEnvVar.make("DATABASE_URL"),
            },
            {
              name: "STRIPE_SECRET_KEY",
              label: "STRIPE_SECRET_KEY",
              value: "sk_live_new",
              envVar: ProjectCredentialEnvVar.make("STRIPE_SECRET_KEY"),
            },
          ],
          autoGrant: true,
        });
        assert.equal(saved.savedIds.length, 2);

        const bookmarks = (yield* settings.getSettings).projectCredentialBookmarks[projectId] ?? {};
        assert.isUndefined(bookmarks.existingDb);
        assert.isDefined(bookmarks.existingOther);
        assert.equal(Object.keys(bookmarks).length, 3);

        const env = yield* service.resolveEnvForProject(projectId);
        assert.deepStrictEqual(env, {
          DATABASE_URL: "postgres://new",
          RESEND_API_KEY: "re_keep_me",
          STRIPE_SECRET_KEY: "sk_live_new",
        });

        // No duplicate DATABASE_URL bookmarks, so single-value secret matching remains unambiguous.
        const matched = yield* service.matchSecretRequest(projectId, { label: "DATABASE_URL" });
        assert.isDefined(matched);
        if (matched !== undefined && matched.kind === "single") {
          assert.equal(matched.value, "postgres://new");
        }
      }).pipe(Effect.provide(harness.layer));
    },
  );
});
