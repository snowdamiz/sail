//! The machine's projects, and adding one the way Sail's "Add to another machine" does:
//! `projectClone.start` on the machine's server, which clones and registers the project and
//! shows its progress in Sail, then the env files written in with `projects.writeFile`.

use super::{MachineRuntime, Power};
use crate::projects::{self, Project, ProjectConfiguration, ProjectDescriptor};
use crate::proxy::upstream;
use anyhow::{bail, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::time::Duration;

/// Long enough for a large repository on a slow link.
const CLONE_TIMEOUT: Duration = Duration::from_secs(60 * 60);

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MachineProject {
    /// T3's project id on the machine; while Sail Boat adds it, the local project's id.
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin_project_id: Option<String>,
    pub title: String,
    pub repo_key: Option<String>,
    /// Set while Sail Boat adds it: how far that is, as Sail words clone progress.
    pub status: Option<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparedProject {
    pub project_id: String,
    pub environment_id: String,
    pub cwd: String,
}

fn exact_project<'a>(
    shell: &'a Value,
    descriptor: &ProjectDescriptor,
    origins: &std::collections::HashMap<String, String>,
) -> Result<Option<&'a Value>> {
    let matches: Vec<_> = shell["projects"].as_array().into_iter().flatten()
        .filter(|p| p["deletedAt"].is_null() && descriptor.matches(p) && p["id"].as_str().is_some_and(|id| {
            !id.is_empty() && (p["archivedAt"].is_null()
                || (descriptor.configuration.is_some() && origins.get(id).is_some_and(|origin| descriptor.allows_origin(origin))))
        }))
        .collect();
    let linked: Vec<_> = matches.iter().copied().filter(|p| {
        origins.get(p["id"].as_str().unwrap()).is_some_and(|origin| descriptor.allows_origin(origin))
    }).collect();
    match (linked.as_slice(), matches.as_slice()) {
        ([project], _) => Ok(Some(project)),
        ([], []) => Ok(None),
        ([], [project]) if !origins.contains_key(project["id"].as_str().unwrap()) => {
            if let Some(configuration) = &descriptor.configuration {
                let has_conflicting_settings = (!project["projectIcon"].is_null() && project["projectIcon"] != configuration.icon)
                    || (!project["pinnedAt"].is_null() && !configuration.pinned)
                    || project["scripts"].as_array().is_some_and(|scripts| !scripts.is_empty() && scripts != &configuration.scripts);
                anyhow::ensure!(!has_conflicting_settings, "existing checkout has different project settings: {}", descriptor.title);
            }
            Ok(Some(project))
        },
        _ => bail!("ambiguous or already linked project: {}", descriptor.title),
    }
}

impl MachineRuntime {
    /// Its projects as last seen: on the machine when it last ran or slept. Never wakes it.
    pub fn projects(&self) -> Vec<MachineProject> {
        let adding = self.adding.lock().unwrap().clone();
        let mut out: Vec<MachineProject> = self
            .projects
            .lock()
            .unwrap()
            .iter()
            .filter(|p| !adding.iter().any(|a| a.repo_key.is_some() && a.repo_key == p.repo_key))
            .cloned()
            .collect();
        let record = self.record.read().unwrap();
        for project in &mut out {
            project.origin_project_id = record.project_origins.get(&project.id).cloned();
        }
        out.extend(adding);
        out
    }

    pub(super) fn set_projects_from(&self, shell: &Value) {
        let scratch = self.cache.lock().unwrap().scratch_root();
        let projects = projects::live(shell)
            // Sail lists its scratch folder as "No project", not as a project.
            .filter(|p| scratch.is_none() || p["workspaceRoot"].as_str() != scratch.as_deref())
            .map(|p| MachineProject {
                id: p["id"].as_str().unwrap_or_default().to_owned(),
                origin_project_id: None,
                title: p["title"].as_str().unwrap_or_default().to_owned(),
                repo_key: projects::repo_key(p),
                status: None,
            })
            .collect();
        *self.projects.lock().unwrap() = projects;
        self.shared.changed();
    }

    /// Reads the projects from the machine if it runs.
    pub async fn refresh_projects(&self) {
        if self.power() != Power::Running {
            return;
        }
        match self.shell_snapshot().await {
            Ok(shell) => self.set_projects_from(&shell),
            Err(e) => tracing::warn!("reading projects on {}: {e:#}", self.id()),
        }
    }

    /// Clones `project` from this computer's Sail onto the machine and copies `files` (path,
    /// contents) into it. Resolves when the clone is done; the project shows in Sail, with
    /// the clone's progress, as soon as it starts.
    pub async fn add_project(&self, project: &Project, files: Vec<(String, String)>) -> Result<Vec<String>> {
        let _guard = self.preparing_project.lock().await;
        if self.projects.lock().unwrap().iter().any(|p| p.repo_key.as_deref() == Some(&project.repo_key)) {
            bail!("{} is already on {}", project.title, self.record().name);
        }
        let descriptor = ProjectDescriptor::from(project);
        self.begin_adding(&descriptor)?;
        let result = async {
            self.ensure_awake().await?;
            self.kept_awake(self.clone_project(&descriptor, files)).await
        }
        .await;
        self.finish_adding(&descriptor).await;
        result
    }

    fn begin_adding(&self, project: &ProjectDescriptor) -> Result<()> {
        {
            let mut adding = self.adding.lock().unwrap();
            if adding.iter().any(|a| a.repo_key.as_deref() == Some(&project.repo_key)) {
                bail!("{} is already being added", project.title);
            }
            adding.push(MachineProject {
                id: project.id.clone(),
                origin_project_id: None,
                title: project.title.clone(),
                repo_key: Some(project.repo_key.clone()),
                status: Some("Waking the machine".into()),
            });
        }
        self.shared.changed();
        Ok(())
    }

    async fn finish_adding(&self, project: &ProjectDescriptor) {
        self.adding.lock().unwrap().retain(|a| a.repo_key.as_deref() != Some(&project.repo_key));
        self.refresh_projects().await;
        self.shared.changed();
    }

    /// Resolves a logical project on this machine without reading the local Sail installation.
    pub async fn prepare_project(&self, project: &ProjectDescriptor) -> Result<PreparedProject> {
        project.validate()?;
        let _guard = self.preparing_project.lock().await;
        self.ensure_awake().await?;
        self.kept_awake(async {
            let shell = self.shell_snapshot().await?;
            self.set_projects_from(&shell);
            let prepared = if let Some(existing) = exact_project(&shell, project, &self.record().project_origins)? {
                self.prepared(project, existing)?
            } else {
                // A sibling project in the same repository must not be relocated or cloned over.
                let separate_checkout = projects::live(&shell).any(|p| {
                    p["repositoryIdentity"]["canonicalKey"].as_str() == Some(project.repo_key.as_str())
                });
                self.begin_adding(project)?;
                let result = self.prepare_clone(project, separate_checkout).await;
                self.finish_adding(project).await;
                result?
            };
            if let Some(configuration) = &project.configuration {
                self.apply_project_configuration(&prepared.project_id, configuration).await?;
                self.refresh_projects().await;
            }
            Ok(prepared)
        }).await
    }

    fn prepared(&self, descriptor: &ProjectDescriptor, project: &Value) -> Result<PreparedProject> {
        let project_id = project["id"].as_str().unwrap().to_owned();
        if self.record().project_origins.get(&project_id).is_some_and(|origin| !descriptor.allows_origin(origin)) {
            bail!("project is already linked to another logical project");
        }
        self.record_project_origin(project_id.clone(), descriptor.id.clone());
        Ok(PreparedProject {
            project_id,
            environment_id: self.record().environment_id,
            cwd: project["workspaceRoot"].as_str().unwrap().to_owned(),
        })
    }

    async fn prepare_clone(&self, project: &ProjectDescriptor, separate_checkout: bool) -> Result<PreparedProject> {
        let requested_id = uuid();
        let (project_id, cwd) = self.tracked_clone(project, &requested_id, separate_checkout).await?;
        if !project.subdirectory.is_empty() {
            if project_id != requested_id {
                bail!("the clone destination belongs to an existing project");
            }
            upstream::call(
                &self.upstream_url(), &self.upstream_token(), "projects.mutate",
                json!({
                    "type": "project.update", "commandId": uuid(), "projectId": project_id,
                    "workspaceRoot": format!("{}/{}", cwd.trim_end_matches('/'), project.subdirectory),
                }),
            ).await?;
        }
        // The tracker publishes done before refreshing repository identity. Wait until the live
        // project is observable with its exact identity so the next prepare can reuse it.
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let shell = self.shell_snapshot().await?;
                if let Some(found) = projects::live(&shell).find(|p| p["id"] == project_id && project.matches(p)) {
                    self.set_projects_from(&shell);
                    return self.prepared(project, found);
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        }).await.map_err(|_| anyhow::anyhow!("cloned project did not report the requested repository and directory"))?
    }

    async fn tracked_clone(&self, project: &ProjectDescriptor, requested_id: &str, separate_checkout: bool) -> Result<(String, String)> {
        let (url, token) = (self.upstream_url(), self.upstream_token());
        let config = upstream::call(&url, &token, "server.getConfig", json!({})).await?;
        let mut destination = projects::clone_destination(&config["settings"], project);
        if separate_checkout {
            destination.push_str(&format!("-{requested_id}"));
        }
        let started = upstream::call(
            &url,
            &token,
            "projectClone.start",
            json!({
                "projectId": requested_id,
                "title": project.title,
                "createdAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                "remoteUrl": projects::https_clone_url(&project.remote_url),
                "destinationPath": destination,
            }),
        )
        .await
        .map_err(|e| explain_clone_failure(e, &self.record().name))?;
        // The server clones for the existing project when one already owns the destination.
        let project_id = started["projectId"].as_str().filter(|id| !id.is_empty()).ok_or_else(|| anyhow::anyhow!("clone did not return a project id"))?.to_owned();
        let cwd = started["cwd"].as_str().filter(|cwd| !cwd.is_empty()).ok_or_else(|| anyhow::anyhow!("clone did not return a checkout directory"))?.to_owned();
        self.set_adding_status(&project.repo_key, "Connecting");

        let (outcome, _) = upstream::subscribe_until(&url, &token, "subscribeProjectClones", json!({}), CLONE_TIMEOUT, |clones| {
            let clone = clones.as_array()?.iter().find(|c| c["projectId"] == project_id.as_str())?;
            match clone["phase"].as_str()? {
                "done" => Some(Ok(())),
                "failed" => Some(Err(clone["error"].as_str().unwrap_or("the clone failed").to_owned())),
                "cancelled" => Some(Err("the clone was cancelled in Sail".to_owned())),
                _ => {
                    self.set_adding_status(&project.repo_key, &progress(clone));
                    None
                }
            }
        })
        .await?;
        match outcome {
            Some(Ok(())) => {}
            Some(Err(e)) => return Err(explain_clone_failure(anyhow::anyhow!(e), &self.record().name)),
            None => bail!("Sail stopped reporting the clone"),
        }
        Ok((project_id, cwd))
    }

    /// Returns the files that could not be copied; the log says why.
    async fn clone_project(&self, project: &ProjectDescriptor, files: Vec<(String, String)>) -> Result<Vec<String>> {
        let (project_id, cwd) = self.tracked_clone(project, &uuid(), false).await?;
        self.record_project_origin(project_id, project.id.clone());
        let (url, token) = (self.upstream_url(), self.upstream_token());

        let mut failed = Vec::new();
        for (path, contents) in files {
            let relative = if project.subdirectory.is_empty() { path.clone() } else { format!("{}/{path}", project.subdirectory) };
            let written = upstream::call(
                &url,
                &token,
                "projects.writeFile",
                json!({ "cwd": cwd, "relativePath": relative, "contents": contents }),
            )
            .await;
            if let Err(e) = written {
                tracing::warn!("writing {path} on {}: {e:#}", self.id());
                failed.push(path);
            }
        }
        Ok(failed)
    }

    pub(crate) fn record_project_origin(&self, destination_id: String, source_id: String) {
        self.update_record(|record| {
            record.project_origins.insert(destination_id, source_id);
        });
    }

    async fn apply_project_configuration(&self, project_id: &str, configuration: &ProjectConfiguration) -> Result<()> {
        upstream::call(
            &self.upstream_url(), &self.upstream_token(), "projects.mutate",
            json!({
                "type": "project.update", "commandId": uuid(), "projectId": project_id,
                "title": configuration.title, "projectIcon": configuration.icon,
                "pinned": configuration.pinned, "archived": configuration.archived,
                "scripts": configuration.scripts,
            }),
        ).await?;
        Ok(())
    }

    pub async fn sync_project_configuration(
        &self,
        logical_project_id: &str,
        project_id: &str,
        configuration: &ProjectConfiguration,
    ) -> Result<bool> {
        configuration.validate()?;
        anyhow::ensure!(!logical_project_id.trim().is_empty() && !project_id.trim().is_empty(), "invalid project association");
        let _guard = self.preparing_project.lock().await;
        if self.power() != Power::Running || self.is_stopping()
            || self.upstream_url().is_empty() || self.upstream_token().is_empty()
            || self.record().project_origins.get(project_id).map(String::as_str) != Some(logical_project_id)
        {
            return Ok(false);
        }
        self.apply_project_configuration(project_id, configuration).await?;
        self.refresh_projects().await;
        Ok(true)
    }

    /// Pushes scoped, authorized credentials for one project to a running machine over its
    /// authenticated upstream channel. Returns `Ok(false)` without waking a stopped machine.
    pub async fn sync_project_credentials(
        &self,
        project_id: &str,
        credentials: Vec<Value>,
    ) -> Result<bool> {
        if self.power() != Power::Running {
            return Ok(false);
        }
        let (url, token) = (self.upstream_url(), self.upstream_token());
        if url.is_empty() || token.is_empty() {
            return Ok(false);
        }
        upstream::call(
            &url,
            &token,
            "secrets.syncProjectCredentials",
            json!({
                "projectId": project_id,
                "credentials": credentials,
            }),
        )
        .await
        .map_err(|_| anyhow::anyhow!("syncing project credentials to {}", self.record().name))?;
        Ok(true)
    }

    /// Pushes synced LLM provider auth credentials to a running machine over its authenticated
    /// upstream channel and refreshes cached provider statuses when anything changed.
    /// Returns `Ok(false)` without waking a stopped machine.
    pub async fn sync_provider_auth(&self, bundle: Value) -> Result<bool> {
        if self.power() != Power::Running {
            return Ok(false);
        }
        let (url, token) = (self.upstream_url(), self.upstream_token());
        if url.is_empty() || token.is_empty() {
            return Ok(false);
        }
        let result = upstream::call(
            &url,
            &token,
            "provider.auth.importBundle",
            json!({
                "bundle": bundle,
            }),
        )
        .await
        .map_err(|_| anyhow::anyhow!("syncing provider auth to {}", self.record().name))?;
        if result["changed"] == true {
            if let Ok(refreshed) = upstream::call(
                &url,
                &token,
                "server.refreshProviders",
                json!({ "reloadSecrets": true }),
            )
            .await
            {
                self.cache
                    .lock()
                    .unwrap()
                    .fold_providers(&refreshed["providers"]);
                self.save_cache();
                self.shared.changed();
            }
        }
        Ok(true)
    }

    fn set_adding_status(&self, repo_key: &str, status: &str) {
        if let Some(a) = self.adding.lock().unwrap().iter_mut().find(|a| a.repo_key.as_deref() == Some(repo_key)) {
            a.status = Some(status.to_owned());
        }
        self.shared.changed();
    }
}

/// T3's `projectCloneProgressSummary`: "Receiving objects · 42% · 1.2 MiB/s".
fn progress(clone: &Value) -> String {
    let stage = match clone["stage"].as_str().unwrap_or_default() {
        "counting" => "Counting objects",
        "receiving" => "Receiving objects",
        "resolving" => "Resolving deltas",
        "checkout" => "Checking out files",
        _ => "Connecting",
    };
    let mut parts = vec![stage.to_owned()];
    if let Some(percent) = clone["percent"].as_u64() {
        parts.push(format!("{percent}%"));
    }
    if clone["stalled"] == true {
        parts.push("Stalled".into());
    } else if let Some(detail) = clone["detail"].as_str().filter(|d| !d.is_empty()) {
        parts.push(detail.to_owned());
    }
    parts.join(" · ")
}

/// A clone the git host turned away: the machine's git uses the GitHub login Boat gives every
/// sandbox, the one of the Boat account.
fn explain_clone_failure(e: anyhow::Error, machine: &str) -> anyhow::Error {
    let text = format!("{e:#}");
    let auth = ["Authentication failed", "could not read Username", "Permission denied", "Repository not found", "terminal prompts disabled"]
        .iter()
        .any(|s| text.contains(s));
    if auth {
        anyhow::anyhow!("{text}\n{machine} uses the GitHub login of your Boat account, which has no access to this repo.")
    } else {
        e
    }
}

/// A random v4 UUID, the form of T3's project ids.
fn uuid() -> String {
    let b: [u8; 16] = rand::random();
    let hex = |r: std::ops::Range<usize>| b[r].iter().map(|x| format!("{x:02x}")).collect::<String>();
    format!(
        "{}-{}-4{}-{:x}{}-{}",
        hex(0..4),
        hex(4..6),
        &hex(6..8)[1..],
        8 | (b[8] & 0x3),
        &hex(8..10)[1..],
        hex(10..16)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boat::Boat;
    use crate::machine::{Event, Shared};
    use crate::store::{Machine, Settings};
    use crate::t3desktop::T3Desktop;
    use std::sync::{Arc, Mutex, RwLock};

    fn old_machine_record() -> Machine {
        serde_json::from_value(json!({
            "id": "machine",
            "sandboxId": "sandbox",
            "name": "Boat",
            "size": "small",
            "upstreamUrl": "",
            "upstreamToken": "",
            "watchdogUrl": "",
            "watchdogSecret": "",
            "localPort": 0,
            "t3Version": "",
            "provisionRevision": "",
            "environmentId": "environment",
            "clientTokens": [],
            "linkTokens": [],
            "createdAt": 0
        }))
        .unwrap()
    }

    fn descriptor(subdirectory: &str) -> ProjectDescriptor {
        serde_json::from_value(json!({
            "id": "logical", "title": "Project", "remoteUrl": "git@example.test:team/repo.git",
            "repoKey": "example.test/team/repo", "subdirectory": subdirectory
        })).unwrap()
    }

    fn checkout(id: &str, root: &str, cwd: &str) -> Value {
        json!({"id": id, "title": "Project", "workspaceRoot": cwd,
            "repositoryIdentity": {"canonicalKey": "example.test/team/repo", "rootPath": root}})
    }

    #[test]
    fn prepare_project_matches_exact_live_directory_and_prefers_linked_project() {
        let project = descriptor("pkg");
        let mut archived = checkout("archived", "/repo", "/repo/pkg");
        archived["archivedAt"] = json!("today");
        let mut unknown = checkout("unknown", "/repo", "/repo/pkg");
        unknown["repositoryIdentity"]["rootPath"] = Value::Null;
        let mut wrong_repo = checkout("wrong", "/repo", "/repo/pkg");
        wrong_repo["repositoryIdentity"]["canonicalKey"] = json!("example.test/other/repo");
        wrong_repo["repositoryIdentity"]["origin"] = json!({"canonicalKey":"example.test/team/repo"});
        let mut shell = json!({"projects": [
            checkout("root", "/repo", "/repo"), checkout("sibling", "/repo", "/repo/pkg-other"),
            checkout("exact", "/repo", "/repo/pkg"), archived, unknown, wrong_repo,
        ]});
        let mut origins = std::collections::HashMap::new();
        assert_eq!(exact_project(&shell, &project, &origins).unwrap().unwrap()["id"], "exact");
        shell["projects"].as_array_mut().unwrap().push(checkout("duplicate", "/other", "/other/pkg"));
        assert!(exact_project(&shell, &project, &origins).is_err());
        origins.insert("exact".into(), "logical".into());
        assert_eq!(exact_project(&shell, &project, &origins).unwrap().unwrap()["id"], "exact");
        let mut migrating = descriptor("pkg");
        origins.insert("exact".into(), "legacy-source".into());
        assert!(exact_project(&shell, &migrating, &origins).is_err());
        migrating.legacy_origin_ids.push("legacy-source".into());
        assert_eq!(exact_project(&shell, &migrating, &origins).unwrap().unwrap()["id"], "exact");
        assert_eq!(exact_project(&shell, &descriptor(""), &origins).unwrap().unwrap()["id"], "root");
    }

    #[test]
    fn prepare_does_not_overwrite_unassociated_checkout_settings() {
        let mut project = descriptor("");
        project.configuration = Some(serde_json::from_value(json!({
            "title": "Project", "icon": null, "pinned": false, "archived": false, "scripts": [],
        })).unwrap());
        let mut existing = checkout("existing", "/repo", "/repo");
        existing["scripts"] = json!([{"id": "local-script"}]);
        let shell = json!({"projects": [existing]});
        assert!(exact_project(&shell, &project, &Default::default()).is_err());
    }

    #[test]
    fn prepare_project_rejects_non_relative_descriptor_paths() {
        for dir in ["../pkg", "/pkg", "pkg/../other", "pkg\\other", "pkg//other"] {
            assert!(descriptor(dir).validate().is_err(), "{dir}");
        }
        for dir in ["", "pkg", "pkg/nested"] {
            descriptor(dir).validate().unwrap();
        }
        let mut project = descriptor("");
        project.repo_key = "../repo".into();
        assert!(project.validate().is_err());
    }

    #[tokio::test]
    async fn prepare_project_clones_once_without_copying_files_or_changing_sibling() {
        use axum::{Json, Router, extract::ws::{Message, WebSocketUpgrade}, routing::{get, post}};

        let sibling = checkout("sibling", "/existing", "/existing");
        let shell = Arc::new(Mutex::new(json!({"projects": [sibling.clone()]})));
        let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
        let clone_id = Arc::new(Mutex::new(String::new()));
        let app = Router::new()
            .route("/.well-known/t3/environment", get(|| async { Json(json!({"environmentId": "environment"})) }))
            .route("/activity", post(|| async { axum::http::StatusCode::OK }))
            .route("/api/orchestration/shell", get({
                let shell = shell.clone();
                move || { let shell = shell.clone(); async move { Json(shell.lock().unwrap().clone()) } }
            }))
            .route("/ws", get({
                let (shell, requests, clone_id) = (shell.clone(), requests.clone(), clone_id.clone());
                move |ws: WebSocketUpgrade| {
                    let (shell, requests, clone_id) = (shell.clone(), requests.clone(), clone_id.clone());
                    async move { ws.on_upgrade(move |mut socket| async move {
                        let Some(Ok(Message::Text(text))) = socket.recv().await else { return };
                        let request: Value = serde_json::from_str(&text).unwrap();
                        requests.lock().unwrap().push(request.clone());
                        let payload = &request["payload"];
                        let value = match request["tag"].as_str().unwrap() {
                            "server.getConfig" => json!({"settings": {"addProjectBaseDirectory": "/clones"}}),
                            "projectClone.start" => {
                                let id = payload["projectId"].as_str().unwrap();
                                let cwd = payload["destinationPath"].as_str().unwrap();
                                assert!(cwd.starts_with("/clones/repo-"));
                                assert_eq!(payload["remoteUrl"], "https://example.test/team/repo.git");
                                *clone_id.lock().unwrap() = id.to_owned();
                                shell.lock().unwrap()["projects"].as_array_mut().unwrap().push(checkout(id, cwd, cwd));
                                json!({"projectId": id, "cwd": cwd})
                            }
                            "subscribeProjectClones" => {
                                let id = clone_id.lock().unwrap().clone();
                                socket.send(Message::Text(json!({"_tag": "Chunk", "requestId": "1",
                                    "values": [[{"projectId": id, "phase": "done"}]]}).to_string().into())).await.unwrap();
                                let _ = socket.recv().await;
                                return;
                            }
                            "projects.mutate" => {
                                assert_eq!(payload["type"], "project.update");
                                assert_eq!(payload["projectId"], *clone_id.lock().unwrap());
                                let mut shell = shell.lock().unwrap();
                                let project = &mut shell["projects"][1];
                                if let Some(root) = payload.get("workspaceRoot") {
                                    assert_eq!(payload.as_object().unwrap().len(), 4);
                                    project["workspaceRoot"] = root.clone();
                                } else {
                                    assert_eq!(payload.as_object().unwrap().len(), 8);
                                    for field in ["title", "projectIcon", "scripts"] {
                                        project[field] = payload[field].clone();
                                    }
                                    for (field, timestamp) in [("pinned", "pinnedAt"), ("archived", "archivedAt")] {
                                        project[timestamp] = if payload[field] == true { json!("now") } else { Value::Null };
                                    }
                                }
                                project.clone()
                            }
                            tag => panic!("unexpected RPC: {tag}"),
                        };
                        socket.send(Message::Text(json!({"_tag": "Exit", "requestId": "1",
                            "exit": {"_tag": "Success", "value": value}}).to_string().into())).await.unwrap();
                    }) }
                }
            }));
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let dir = tempfile::tempdir().unwrap();
        let (events, _receiver) = tokio::sync::mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            boat: Boat::at(dir.path().join("no-boat")), t3: T3Desktop::at(dir.path().join("no-sail")),
            settings: RwLock::new(Settings::default()), events, http: reqwest::Client::new(),
            saving: Mutex::new(Default::default()),
        });
        let mut record = old_machine_record();
        record.upstream_url = url.clone();
        record.watchdog_url = url;
        record.upstream_token = "test-token".into();
        let machine = MachineRuntime::new(shared, record, dir.path().join("machine"));
        machine.set_power(Power::Running);
        let mut project = descriptor("pkg");
        project.configuration = Some(serde_json::from_value(json!({
            "title": "Initial title", "icon": null, "pinned": false, "archived": false, "scripts": [],
        })).unwrap());
        let mut invalid = project.clone();
        invalid.configuration.as_mut().unwrap().title.clear();
        assert!(machine.prepare_project(&invalid).await.is_err());
        assert!(requests.lock().unwrap().is_empty());
        let mut bare = project.clone();
        bare.configuration = None;
        let (first, second) = tokio::join!(machine.prepare_project(&project), machine.prepare_project(&bare));
        let first = first.unwrap();
        assert_eq!(first, second.unwrap());
        assert_eq!(shell.lock().unwrap()["projects"][1]["title"], "Initial title");
        project = bare;
        assert_eq!(first, machine.prepare_project(&project).await.unwrap());
        assert_eq!(first.environment_id, "environment");
        assert!(first.cwd.ends_with("/pkg"));
        assert_eq!(machine.record().project_origins.get(&first.project_id), Some(&project.id));
        assert_eq!(serde_json::to_value(&first).unwrap(), json!({
            "projectId": first.project_id, "environmentId": "environment", "cwd": first.cwd,
        }));
        let restored = MachineRuntime::new(machine.shared.clone(), machine.record(), dir.path().join("restored"));
        restored.set_power(Power::Running);
        assert_eq!(first, restored.prepare_project(&project).await.unwrap());
        let mut root = descriptor("");
        root.id = "root-logical".into();
        assert_eq!(restored.prepare_project(&root).await.unwrap(), PreparedProject {
            project_id: "sibling".into(), environment_id: "environment".into(), cwd: "/existing".into(),
        });
        assert_eq!(shell.lock().unwrap()["projects"][0], sibling);
        assert_eq!(requests.lock().unwrap().iter().map(|r| r["tag"].as_str().unwrap()).collect::<Vec<_>>(),
            ["server.getConfig", "projectClone.start", "subscribeProjectClones", "projects.mutate", "projects.mutate"]);
        let configuration_json = json!({
            "title": "Logical title", "icon": {"kind": "lucide", "name": "folder-code", "color": "blue"},
            "pinned": true, "archived": true,
            "scripts": [{"id": "check", "name": "Check", "command": "not executed", "icon": "test",
                "runOnWorktreeCreate": true, "runOnSettle": true, "async": false}],
        });
        let mut configured = project.clone();
        configured.configuration = Some(serde_json::from_value(configuration_json.clone()).unwrap());
        assert_eq!(restored.prepare_project(&configured).await.unwrap(), first);
        // Re-preparing an archived linked checkout must reuse it rather than clone again.
        assert_eq!(restored.prepare_project(&configured).await.unwrap(), first);
        {
            let requests = requests.lock().unwrap();
            let payload = &requests.last().unwrap()["payload"];
            assert_eq!(payload["title"], configuration_json["title"]);
            assert_eq!(payload["projectIcon"], configuration_json["icon"]);
            assert_eq!(payload["pinned"], true);
            assert_eq!(payload["archived"], true);
            assert_eq!(payload["scripts"], configuration_json["scripts"]);
            assert_eq!(payload["projectId"], first.project_id);
            assert!(payload.get("workspaceRoot").is_none());
            assert_eq!(requests.len(), 7);
        }
        assert_eq!(shell.lock().unwrap()["projects"][1]["workspaceRoot"], first.cwd);
        let cleared = serde_json::from_value(json!({
            "title": "Unarchived", "icon": null, "pinned": false, "archived": false, "scripts": [],
        })).unwrap();
        assert!(!restored.sync_project_configuration("wrong-logical", &first.project_id, &cleared).await.unwrap());
        assert!(!restored.sync_project_configuration(&project.id, "sibling", &cleared).await.unwrap());
        assert!(!restored.sync_project_configuration(&project.id, "unknown", &cleared).await.unwrap());
        assert!(restored.sync_project_configuration(&project.id, &first.project_id, invalid.configuration.as_ref().unwrap()).await.is_err());
        assert_eq!(requests.lock().unwrap().len(), 7);
        restored.set_power(Power::Stopped);
        assert!(!restored.sync_project_configuration(&project.id, &first.project_id, &cleared).await.unwrap());
        assert_eq!(requests.lock().unwrap().len(), 7);
        restored.set_power(Power::Running);
        assert!(restored.sync_project_configuration(&project.id, &first.project_id, &cleared).await.unwrap());
        assert_eq!(requests.lock().unwrap().len(), 8);
        let shell = shell.lock().unwrap();
        assert_eq!(shell["projects"][0], sibling);
        let updated = &shell["projects"][1];
        assert_eq!(updated["title"], "Unarchived");
        assert_eq!(updated["workspaceRoot"], first.cwd);
        assert!(updated["projectIcon"].is_null());
        assert!(updated["pinnedAt"].is_null());
        assert!(updated["archivedAt"].is_null());
        assert_eq!(updated["scripts"], json!([]));
        server.abort();
    }

    #[test]
    fn project_origins_round_trip_and_default_empty() {
        let mut record = old_machine_record();
        assert!(record.project_origins.is_empty());
        record
            .project_origins
            .insert("destination".into(), "source".into());
        let encoded = serde_json::to_value(&record).unwrap();
        assert_eq!(encoded["projectOrigins"], json!({"destination": "source"}));
        assert_eq!(serde_json::from_value::<Machine>(encoded).unwrap(), record);
    }

    #[test]
    fn project_origins_use_destination_ids_on_the_owning_machine() {
        let dir = tempfile::tempdir().unwrap();
        let (events, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            boat: Boat::at(dir.path().join("boat")),
            t3: T3Desktop::at(dir.path().join("t3")),
            settings: RwLock::new(Settings::default()),
            events,
            http: reqwest::Client::new(),
            saving: Mutex::new(Default::default()),
        });
        let mut record = old_machine_record();
        record
            .project_origins
            .insert("previous".into(), "older-source".into());
        let machine = MachineRuntime::new(shared.clone(), record, dir.path().join("first"));
        let mut other_record = old_machine_record();
        other_record.id = "another-machine".into();
        let other = MachineRuntime::new(shared.clone(), other_record, dir.path().join("second"));
        let shell = json!({"projects": [
            {"id": "returned-id", "title": "Renamed", "repositoryIdentity": {"canonicalKey": "same-repo"}},
            {"id": "existing", "title": "Renamed", "repositoryIdentity": {"canonicalKey": "same-repo"}},
            {"id": "previous", "title": "Previous"}
        ]});
        machine.set_projects_from(&shell);
        other.set_projects_from(&shell);
        machine.record_project_origin("returned-id".into(), "source-id".into());
        machine.record_project_origin("returned-id".into(), "source-id".into());
        assert!(
            std::iter::from_fn(|| receiver.try_recv().ok())
                .any(|event| matches!(event, Event::Persist))
        );

        let reloaded =
            serde_json::from_value(serde_json::to_value(machine.record()).unwrap()).unwrap();
        let restored = MachineRuntime::new(shared, reloaded, dir.path().join("restored"));
        restored.set_projects_from(&shell);
        for view in [machine.projects(), restored.projects()] {
            let encoded = serde_json::to_value(view).unwrap();
            assert_eq!(encoded[0]["originProjectId"], "source-id");
            assert_eq!(encoded[0]["id"], "returned-id");
            assert!(encoded[1].get("originProjectId").is_none());
            assert_eq!(encoded[2]["originProjectId"], "older-source");
        }
        assert!(
            other
                .projects()
                .iter()
                .all(|p| p.origin_project_id.is_none())
        );
    }

    #[test]
    fn uuids_are_v4() {
        let id = uuid();
        assert_eq!(id.len(), 36);
        let parts: Vec<&str> = id.split('-').collect();
        assert_eq!(parts.iter().map(|p| p.len()).collect::<Vec<_>>(), [8, 4, 4, 4, 12]);
        assert!(parts[2].starts_with('4'));
        assert!(matches!(parts[3].chars().next(), Some('8' | '9' | 'a' | 'b')));
    }

    #[tokio::test]
    async fn sync_project_credentials_skips_non_running_machine() {
        let dir = tempfile::tempdir().unwrap();
        let (events, _receiver) = tokio::sync::mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            boat: Boat::at(dir.path().join("boat")),
            t3: T3Desktop::at(dir.path().join("t3")),
            settings: RwLock::new(Settings::default()),
            events,
            http: reqwest::Client::new(),
            saving: Mutex::new(Default::default()),
        });
        let machine = MachineRuntime::new(shared, old_machine_record(), dir.path().join("m"));
        let synced = machine
            .sync_project_credentials("proj-1", vec![json!({"id": "c1", "label": "AWS", "value": "secret"})])
            .await
            .unwrap();
        assert!(!synced);
    }

    #[tokio::test]
    async fn sync_provider_auth_skips_non_running_machine() {
        let dir = tempfile::tempdir().unwrap();
        let (events, _receiver) = tokio::sync::mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            boat: Boat::at(dir.path().join("boat")),
            t3: T3Desktop::at(dir.path().join("t3")),
            settings: RwLock::new(Settings::default()),
            events,
            http: reqwest::Client::new(),
            saving: Mutex::new(Default::default()),
        });
        let machine = MachineRuntime::new(shared, old_machine_record(), dir.path().join("m"));
        let synced = machine
            .sync_provider_auth(json!({
                "version": 1,
                "instances": [],
                "storeBlobs": [],
                "antigravityFiles": [],
                "cliAuth": [],
            }))
            .await
            .unwrap();
        assert!(!synced);
    }

    #[test]
    fn words_progress_like_t3() {
        let c = serde_json::json!({"stage": "receiving", "percent": 42, "detail": "1.2 MiB/s", "stalled": false});
        assert_eq!(progress(&c), "Receiving objects · 42% · 1.2 MiB/s");
    }
}
