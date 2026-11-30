import * as Schema from "effect/Schema";
import { EnvironmentId, NonNegativeInt, ProjectId, TrimmedNonEmptyString } from "./baseSchemas.ts";
import { ProjectIconOverride, ProjectScript } from "./project.ts";

export const LogicalProjectId = TrimmedNonEmptyString.pipe(Schema.brand("LogicalProjectId"));
export type LogicalProjectId = typeof LogicalProjectId.Type;

export const LogicalProjectRepository = Schema.Struct({
  remoteUrl: TrimmedNonEmptyString,
  canonicalKey: TrimmedNonEmptyString,
  relativePath: Schema.String,
});
export type LogicalProjectRepository = typeof LogicalProjectRepository.Type;

export const LogicalProjectCheckout = Schema.Struct({
  environmentId: EnvironmentId,
  projectId: ProjectId,
});
export type LogicalProjectCheckout = typeof LogicalProjectCheckout.Type;

export const LogicalProjectConfiguration = Schema.Struct({
  title: TrimmedNonEmptyString,
  icon: Schema.NullOr(ProjectIconOverride),
  pinned: Schema.Boolean,
  archived: Schema.Boolean,
  scripts: Schema.Array(ProjectScript),
});
export type LogicalProjectConfiguration = typeof LogicalProjectConfiguration.Type;

export const LogicalProject = Schema.Struct({
  id: LogicalProjectId,
  repository: LogicalProjectRepository,
  configuration: LogicalProjectConfiguration,
  revision: NonNegativeInt,
  checkouts: Schema.Array(LogicalProjectCheckout),
});
export type LogicalProject = typeof LogicalProject.Type;

export const LogicalProjectRegisterInput = Schema.Struct({
  remoteUrl: TrimmedNonEmptyString,
  relativePath: Schema.String,
  title: TrimmedNonEmptyString,
  sourceProjectId: Schema.optionalKey(ProjectId),
});
export type LogicalProjectRegisterInput = typeof LogicalProjectRegisterInput.Type;

export const LogicalProjectUpdateInput = Schema.Struct({
  id: LogicalProjectId,
  expectedRevision: NonNegativeInt,
  configuration: LogicalProjectConfiguration,
});
export type LogicalProjectUpdateInput = typeof LogicalProjectUpdateInput.Type;

export const LogicalProjectPrepareInput = Schema.Union([
  Schema.Struct({ id: LogicalProjectId, machineId: TrimmedNonEmptyString }),
  Schema.Struct({ id: LogicalProjectId, localProjectId: ProjectId }),
]);
export type LogicalProjectPrepareInput = typeof LogicalProjectPrepareInput.Type;

export const PreparedLogicalProjectCheckout = Schema.Struct({
  ...LogicalProjectCheckout.fields,
  cwd: TrimmedNonEmptyString,
});
export type PreparedLogicalProjectCheckout = typeof PreparedLogicalProjectCheckout.Type;

export class LogicalProjectError extends Schema.TaggedError<LogicalProjectError>()(
  "LogicalProjectError",
  { message: Schema.String },
) {}
