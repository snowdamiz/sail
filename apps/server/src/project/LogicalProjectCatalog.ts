import {
  EnvironmentId,
  LogicalProject,
  LogicalProjectConfiguration,
  LogicalProjectError,
  LogicalProjectId,
  LogicalProjectRepository,
  ProjectId,
  type LogicalProjectCheckout,
  type LogicalProjectRegisterInput,
  type LogicalProjectUpdateInput,
  type RepositoryIdentity,
} from "@t3tools/contracts";
import {
  cloneUrlProtocol,
  cloneUrlRepositoryPath,
  withoutRemoteUrlCredentials,
} from "@t3tools/shared/cloneUrl";
import * as Context from "effect/Context";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as SecureRandom from "effect/crypto/SecureRandom";
import * as Schema from "effect/Schema";
import * as SqlClient from "effect/sql/SqlClient";
import { sourceControlDefinitions } from "../sourceControl/sourceControlDefinitions.ts";

const decodeProjectRow = Schema.decodeUnknownEffect(
  Schema.Struct({
    id: LogicalProjectId,
    revision: Schema.Number,
    repository: Schema.fromJsonString(LogicalProjectRepository),
    configuration: Schema.fromJsonString(LogicalProjectConfiguration),
  }),
);
const decodeCheckoutRows = Schema.decodeUnknownEffect(
  Schema.Array(Schema.Struct({ environmentId: EnvironmentId, projectId: ProjectId })),
);
const decodeLogicalProject = Schema.decodeUnknownEffect(LogicalProject);
const encodeRepository = Schema.encodeEffect(Schema.fromJsonString(LogicalProjectRepository));
const encodeConfiguration = Schema.encodeEffect(Schema.fromJsonString(LogicalProjectConfiguration));
const isLogicalProjectError = Schema.is(LogicalProjectError);
const failure = (message: string) => new LogicalProjectError({ message });

export class LogicalProjectCatalog extends Context.Service<
  LogicalProjectCatalog,
  {
    readonly list: Effect.Effect<ReadonlyArray<LogicalProject>, LogicalProjectError>;
    readonly register: (
      input: LogicalProjectRegisterInput,
      initialConfiguration?: LogicalProjectConfiguration,
      sourceCheckout?: LogicalProjectCheckout,
    ) => Effect.Effect<LogicalProject, LogicalProjectError>;
    readonly update: (
      input: LogicalProjectUpdateInput,
    ) => Effect.Effect<LogicalProject, LogicalProjectError>;
    readonly bind: (
      id: LogicalProjectId,
      checkout: LogicalProjectCheckout,
    ) => Effect.Effect<LogicalProject, LogicalProjectError>;
  }
>()("t3/project/LogicalProjectCatalog") {}

export function repositorySource(
  input: LogicalProjectRegisterInput,
): LogicalProjectRepository | null {
  const remoteUrl = withoutRemoteUrlCredentials(input.remoteUrl);
  if (cloneUrlProtocol(remoteUrl) === null || cloneUrlRepositoryPath(remoteUrl) === null)
    return null;
  if (/[\u0000-\u001f\u007f]/u.test(remoteUrl) || /[?#]/u.test(remoteUrl)) return null;
  if (/^ssh:\/\//iu.test(remoteUrl)) {
    const url = URL.parse(remoteUrl);
    if (url === null || url.password !== "") return null;
  }
  const relativePath = input.relativePath;
  if (
    relativePath !== "" &&
    relativePath
      .split("/")
      .some(
        (part) =>
          part === "" || part === "." || part === ".." || /[\\:\u0000-\u001f\u007f]/u.test(part),
      )
  )
    return null;
  const canonicalKey = sourceControlDefinitions.repositoryKeyFromRemote(remoteUrl);
  return { remoteUrl, canonicalKey, relativePath };
}

export function matchesLogicalRepository(
  repository: LogicalProjectRepository,
  identity: RepositoryIdentity | null | undefined,
  workspaceRoot: string,
): boolean {
  const root = identity?.rootPath?.replaceAll("\\", "/").replace(/\/$/u, "");
  const cwd = workspaceRoot.replaceAll("\\", "/").replace(/\/$/u, "");
  return (
    identity?.canonicalKey === repository.canonicalKey &&
    root !== undefined &&
    cwd === (repository.relativePath === "" ? root : `${root}/${repository.relativePath}`)
  );
}

const make = Effect.gen(function* () {
  const sql = yield* SqlClient.SqlClient;
  const random = yield* SecureRandom.SecureRandom;

  const read = Effect.fn("LogicalProjectCatalog.read")(function* (id: LogicalProjectId) {
    const rows = yield* sql`
      SELECT logical_project_id AS id, revision, repository_json AS repository,
        configuration_json AS configuration
      FROM logical_projects WHERE logical_project_id = ${id}
    `;
    if (rows.length !== 1) return yield* failure("Logical project not found.");
    const row = yield* decodeProjectRow(rows[0]);
    const checkouts = yield* sql`
      SELECT environment_id AS environmentId, project_id AS projectId
      FROM logical_project_checkouts WHERE logical_project_id = ${id}
      ORDER BY environment_id, project_id
    `.pipe(Effect.flatMap(decodeCheckoutRows));
    return yield* decodeLogicalProject({ ...row, checkouts });
  });

  const list = sql<{ id: LogicalProjectId }>`
    SELECT logical_project_id AS id FROM logical_projects ORDER BY logical_project_id
  `.pipe(
    Effect.flatMap((rows) => Effect.forEach(rows, ({ id }) => read(id))),
    sql.withTransaction,
    Effect.mapError(() => failure("Could not read logical projects.")),
  );

  const register: LogicalProjectCatalog["Service"]["register"] = Effect.fn(
    "LogicalProjectCatalog.register",
  )(function* (input, initialConfiguration, sourceCheckout) {
    const repository = repositorySource(input);
    if (repository === null)
      return yield* failure("Enter a Git remote and a valid repository-relative project path.");
    const id = LogicalProjectId.make(
      sourceCheckout?.projectId ?? `logical-${yield* random.uuidV4().pipe(Effect.orDie)}`,
    );
    const configuration: LogicalProjectConfiguration = initialConfiguration ?? {
      title: input.title,
      icon: null,
      pinned: false,
      archived: false,
      scripts: [],
    };
    return yield* sql
      .withTransaction(
        Effect.gen(function* () {
          yield* sql`
        INSERT INTO logical_projects (logical_project_id, repository_key, relative_path, revision, repository_json, configuration_json)
        VALUES (${id}, ${repository.canonicalKey}, ${repository.relativePath}, 0, ${yield* encodeRepository(repository)}, ${yield* encodeConfiguration(configuration)})
        ON CONFLICT (repository_key, relative_path) DO NOTHING
      `;
          const rows = yield* sql<{ id: LogicalProjectId }>`
        SELECT logical_project_id AS id FROM logical_projects
        WHERE repository_key = ${repository.canonicalKey} AND relative_path = ${repository.relativePath}
      `;
          const existing = rows[0];
          if (existing === undefined) return yield* failure("Could not register logical project.");
          if (sourceCheckout !== undefined) {
            if (existing.id !== id) {
              return yield* failure(
                "This repository is already registered with another project identity.",
              );
            }
            yield* sql`
              INSERT INTO logical_project_checkouts (logical_project_id, environment_id, project_id)
              VALUES (${id}, ${sourceCheckout.environmentId}, ${sourceCheckout.projectId})
              ON CONFLICT (environment_id, project_id) DO NOTHING
            `;
            const bindings = yield* sql<{ id: LogicalProjectId }>`
              SELECT logical_project_id AS id FROM logical_project_checkouts
              WHERE environment_id = ${sourceCheckout.environmentId} AND project_id = ${sourceCheckout.projectId}
            `;
            if (bindings[0]?.id !== id)
              return yield* failure("This checkout belongs to another logical project.");
          }
          return yield* read(existing.id);
        }),
      )
      .pipe(
        Effect.mapError((error) =>
          isLogicalProjectError(error) ? error : failure("Could not register logical project."),
        ),
      );
  });

  const update: LogicalProjectCatalog["Service"]["update"] = Effect.fn(
    "LogicalProjectCatalog.update",
  )(function* (input) {
    return yield* sql
      .withTransaction(
        Effect.gen(function* () {
          const rows = yield* sql`
        UPDATE logical_projects SET configuration_json = ${yield* encodeConfiguration(input.configuration)}, revision = revision + 1
        WHERE logical_project_id = ${input.id} AND revision = ${input.expectedRevision}
        RETURNING revision
      `;
          if (rows.length !== 1)
            return yield* failure("Project configuration changed. Reload it before saving.");
          return yield* read(input.id);
        }),
      )
      .pipe(
        Effect.mapError((error) =>
          isLogicalProjectError(error) ? error : failure("Could not update logical project."),
        ),
      );
  });

  const bind: LogicalProjectCatalog["Service"]["bind"] = Effect.fn("LogicalProjectCatalog.bind")(
    function* (id, checkout) {
      return yield* sql
        .withTransaction(
          Effect.gen(function* () {
            yield* read(id);
            yield* sql`
        INSERT INTO logical_project_checkouts (logical_project_id, environment_id, project_id)
        VALUES (${id}, ${checkout.environmentId}, ${checkout.projectId})
        ON CONFLICT (environment_id, project_id) DO NOTHING
      `;
            const rows = yield* sql<{ id: LogicalProjectId }>`
        SELECT logical_project_id AS id FROM logical_project_checkouts
        WHERE environment_id = ${checkout.environmentId} AND project_id = ${checkout.projectId}
      `;
            if (rows[0]?.id !== id)
              return yield* failure("This checkout belongs to another logical project.");
            return yield* read(id);
          }),
        )
        .pipe(
          Effect.mapError((error) =>
            isLogicalProjectError(error) ? error : failure("Could not bind project checkout."),
          ),
        );
    },
  );

  return LogicalProjectCatalog.of({ list, register, update, bind });
});

export const layer = Layer.effect(LogicalProjectCatalog, make);
