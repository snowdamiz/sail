import * as Effect from "effect/Effect";
import * as SqlClient from "effect/sql/SqlClient";

export default Effect.gen(function* () {
  const sql = yield* SqlClient.SqlClient;
  yield* sql`
    CREATE TABLE logical_projects (
      logical_project_id TEXT PRIMARY KEY,
      repository_key TEXT NOT NULL,
      relative_path TEXT NOT NULL,
      revision INTEGER NOT NULL,
      repository_json TEXT NOT NULL,
      configuration_json TEXT NOT NULL,
      UNIQUE (repository_key, relative_path)
    )
  `;
  yield* sql`
    CREATE TABLE logical_project_checkouts (
      logical_project_id TEXT NOT NULL REFERENCES logical_projects(logical_project_id),
      environment_id TEXT NOT NULL,
      project_id TEXT NOT NULL,
      PRIMARY KEY (environment_id, project_id)
    )
  `;
  yield* sql`
    CREATE INDEX idx_logical_project_checkouts_project
    ON logical_project_checkouts (logical_project_id, environment_id)
  `;
});
