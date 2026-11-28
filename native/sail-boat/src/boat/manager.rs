use crate::process::command;
use anyhow::{anyhow, bail, Context, Result};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::collections::HashSet;
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{watch, Notify};

const DEFAULT_DOWNLOAD_BASE_URL: &str = "https://boat.dev";
const SELF_UPDATE_TIMEOUT: Duration = Duration::from_secs(120);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);
const VERSION_PROBE_TIMEOUT: Duration = Duration::from_secs(15);
pub(super) const SPAWN_BUSY_RETRY_CAP: Duration = Duration::from_secs(2);
const SETTLE_DELAY: Duration = Duration::from_secs(5);
const BACKOFF_STEPS_SECS: [u64; 3] = [5 * 60, 15 * 60, 60 * 60];

const EXE_NAME: &str = if cfg!(windows) { "boat.exe" } else { "boat" };

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum BoatCliManagement {
    Missing,
    InvalidOverride,
    Override,
    External,
    Managed,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum BoatCliUpdateState {
    #[default]
    Idle,
    Updating,
    UpToDate,
    Updated {
        previous_version: Option<String>,
    },
    Failed {
        message: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BoatCliStatus {
    pub version: Option<String>,
    pub management: BoatCliManagement,
    pub update: BoatCliUpdateState,
    pub last_checked_at: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "outcome", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum UpdateOutcome {
    UpToDate {
        version: Option<String>,
    },
    Updated {
        version: Option<String>,
        previous_version: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateError {
    Refused(String),
    Failed(String),
}

impl std::fmt::Display for UpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(msg) | Self::Failed(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for UpdateError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExternalOrigin {
    AsciiBin,
    Path,
}

#[derive(Debug)]
pub(super) struct Generation {
    id: String,
    dir: PathBuf,
    bin: PathBuf,
    version: Mutex<Option<String>>,
}

impl Generation {
    fn version(&self) -> Option<String> {
        self.version.lock().unwrap().clone()
    }

    fn set_version_if_empty(&self, version: String) -> bool {
        let mut slot = self.version.lock().unwrap();
        if slot.is_none() {
            *slot = Some(version);
            true
        } else {
            false
        }
    }
}

#[derive(Clone, Debug)]
enum Selection {
    Override {
        path: PathBuf,
        version: Option<String>,
    },
    InvalidOverride,
    Managed(Arc<Generation>),
    External {
        origin: ExternalOrigin,
        path: PathBuf,
        version: Option<String>,
    },
    Missing,
}

impl Selection {
    fn management(&self) -> BoatCliManagement {
        match self {
            Self::Missing => BoatCliManagement::Missing,
            Self::InvalidOverride => BoatCliManagement::InvalidOverride,
            Self::Override { .. } => BoatCliManagement::Override,
            Self::External { .. } => BoatCliManagement::External,
            Self::Managed(_) => BoatCliManagement::Managed,
        }
    }

    fn version(&self) -> Option<String> {
        match self {
            Self::Override { version, .. } | Self::External { version, .. } => version.clone(),
            Self::Managed(generation) => generation.version(),
            Self::InvalidOverride | Self::Missing => None,
        }
    }

    fn is_available(&self) -> bool {
        matches!(self, Self::Override { .. } | Self::External { .. } | Self::Managed(_))
    }

    fn lease(&self) -> Result<ExecutableLease> {
        match self {
            Self::Override { path, .. } | Self::External { path, .. } => {
                Ok(ExecutableLease::Path(path.clone()))
            }
            Self::Managed(generation) => Ok(ExecutableLease::Managed(generation.clone())),
            Self::InvalidOverride => {
                bail!("SAIL_BOAT_BIN does not point to an executable Boat CLI")
            }
            Self::Missing => bail!("Boat CLI is not installed"),
        }
    }
}

pub(super) enum ExecutableLease {
    Path(PathBuf),
    Managed(Arc<Generation>),
}

impl ExecutableLease {
    pub(super) fn path(&self) -> &Path {
        match self {
            Self::Path(path) => path,
            Self::Managed(generation) => &generation.bin,
        }
    }
}

pub struct BoatForward {
    child: tokio::process::Child,
    _lease: ExecutableLease,
}

impl BoatForward {
    pub(super) fn new(child: tokio::process::Child, lease: ExecutableLease) -> Self {
        Self { child, _lease: lease }
    }

    pub async fn kill(&mut self) -> std::io::Result<()> {
        self.child.kill().await
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct CliReceipt {
    active_id: Option<String>,
    previous_id: Option<String>,
    enrolled: bool,
    last_checked_at_ms: Option<u64>,
    consecutive_failures: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UpdateTrigger {
    Install,
    Manual,
    Background,
}

#[derive(Clone, Debug)]
pub(super) struct DiscoveryConfig {
    pub(super) override_bin: Option<OsString>,
    pub(super) ascii_bin: Option<PathBuf>,
    pub(super) path_bin: Option<PathBuf>,
    pub(super) download_base_url: String,
    pub(super) platform: Option<&'static str>,
}

impl DiscoveryConfig {
    fn from_env() -> Self {
        let override_bin = std::env::var_os("SAIL_BOAT_BIN").filter(|v| !v.is_empty());
        let ascii_bin = dirs::home_dir().map(|h| h.join(".ascii").join("bin").join(EXE_NAME));
        let path_bin = which::which("boat").ok();
        Self {
            override_bin,
            ascii_bin,
            path_bin,
            download_base_url: DEFAULT_DOWNLOAD_BASE_URL.to_owned(),
            platform: None,
        }
    }
}

type InFlightResult = std::result::Result<UpdateOutcome, UpdateError>;
type ClockFn = Arc<dyn Fn() -> u64 + Send + Sync>;

struct ManagerState {
    selection: Selection,
    previous_gen: Option<Arc<Generation>>,
    retired: Vec<Arc<Generation>>,
    receipt: CliReceipt,
    update: BoatCliUpdateState,
    in_flight: Option<watch::Receiver<Option<InFlightResult>>>,
}

pub(super) struct Manager {
    cli_dir: Option<PathBuf>,
    discovery: DiscoveryConfig,
    clock: ClockFn,
    on_change: Arc<dyn Fn() + Send + Sync>,
    op_lock: tokio::sync::Mutex<()>,
    wake_maintenance: Notify,
    state: Mutex<ManagerState>,
}

impl std::fmt::Debug for Manager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Manager")
            .field("cli_dir", &self.cli_dir)
            .field("status", &self.status())
            .finish()
    }
}

impl Manager {
    pub(super) fn discover(data_dir: &Path, on_change: Arc<dyn Fn() + Send + Sync>) -> Arc<Self> {
        Self::new_inner(
            Some(data_dir.join("cli")),
            DiscoveryConfig::from_env(),
            Arc::new(now_ms),
            on_change,
        )
    }

    #[cfg(test)]
    pub(super) fn fixed(bin: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            cli_dir: None,
            discovery: DiscoveryConfig {
                override_bin: Some(bin.as_os_str().to_os_string()),
                ascii_bin: None,
                path_bin: None,
                download_base_url: DEFAULT_DOWNLOAD_BASE_URL.to_owned(),
                platform: None,
            },
            clock: Arc::new(now_ms),
            on_change: Arc::new(|| {}),
            op_lock: tokio::sync::Mutex::new(()),
            wake_maintenance: Notify::new(),
            state: Mutex::new(ManagerState {
                selection: Selection::Override { path: bin, version: None },
                previous_gen: None,
                retired: Vec::new(),
                receipt: CliReceipt::default(),
                update: BoatCliUpdateState::Idle,
                in_flight: None,
            }),
        })
    }

    #[cfg(test)]
    pub(super) fn new_for_test(
        data_dir: &Path,
        discovery: DiscoveryConfig,
        clock: ClockFn,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Arc<Self> {
        Self::new_inner(Some(data_dir.join("cli")), discovery, clock, on_change)
    }

    fn new_inner(
        cli_dir: Option<PathBuf>,
        discovery: DiscoveryConfig,
        clock: ClockFn,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Arc<Self> {
        let receipt = cli_dir
            .as_deref()
            .and_then(|dir| load_receipt(dir).ok())
            .unwrap_or_default();

        if let Some(dir) = cli_dir.as_deref() {
            cleanup_stale_staging(dir);
        }

        let (selection, previous_gen) =
            resolve_initial(cli_dir.as_deref(), &receipt, &discovery);

        Arc::new(Self {
            cli_dir,
            discovery,
            clock,
            on_change,
            op_lock: tokio::sync::Mutex::new(()),
            wake_maintenance: Notify::new(),
            state: Mutex::new(ManagerState {
                selection,
                previous_gen,
                retired: Vec::new(),
                receipt,
                update: BoatCliUpdateState::Idle,
                in_flight: None,
            }),
        })
    }

    pub(super) fn is_available(&self) -> bool {
        self.state.lock().unwrap().selection.is_available()
    }

    pub(super) fn status(&self) -> BoatCliStatus {
        let st = self.state.lock().unwrap();
        BoatCliStatus {
            version: st.selection.version(),
            management: st.selection.management(),
            update: st.update.clone(),
            last_checked_at: st.receipt.last_checked_at_ms,
        }
    }

    pub(super) fn acquire_lease(&self) -> Result<ExecutableLease> {
        self.state.lock().unwrap().selection.lease()
    }

    pub(super) async fn probe_initial_version(&self) {
        let (lease, already_known) = {
            let st = self.state.lock().unwrap();
            let known = st.selection.version().is_some();
            (st.selection.lease().ok(), known)
        };
        if already_known {
            return;
        }
        let Some(lease) = lease else { return };
        let Ok(version) = probe_version(lease.path()).await else {
            return;
        };
        let changed = {
            let mut st = self.state.lock().unwrap();
            match (&mut st.selection, &lease) {
                (Selection::Override { path, version: slot }, ExecutableLease::Path(lp))
                    if path == lp && slot.is_none() =>
                {
                    *slot = Some(version);
                    true
                }
                (Selection::External { path, version: slot, .. }, ExecutableLease::Path(lp))
                    if path == lp && slot.is_none() =>
                {
                    *slot = Some(version);
                    true
                }
                (Selection::Managed(generation), ExecutableLease::Managed(lg))
                    if Arc::ptr_eq(generation, lg) =>
                {
                    generation.set_version_if_empty(version)
                }
                _ => false,
            }
        };
        if changed {
            self.notify_change();
        }
    }

    pub(super) async fn ensure_available(&self) -> Result<()> {
        {
            let st = self.state.lock().unwrap();
            match &st.selection {
                Selection::Override { .. }
                | Selection::Managed(_)
                | Selection::External { .. } => return Ok(()),
                Selection::InvalidOverride => {
                    bail!("SAIL_BOAT_BIN does not point to an executable Boat CLI");
                }
                Selection::Missing => {}
            }
        }
        self.run_single_flight(UpdateTrigger::Install)
            .await
            .map(|_| ())
            .map_err(|e| anyhow!("{e}"))
    }

    pub(super) async fn update_now(&self) -> std::result::Result<UpdateOutcome, UpdateError> {
        self.run_single_flight(UpdateTrigger::Manual).await
    }

    pub(super) async fn run_background_update(
        &self,
    ) -> std::result::Result<UpdateOutcome, UpdateError> {
        self.run_single_flight(UpdateTrigger::Background).await
    }

    pub(super) async fn run_maintenance(
        &self,
        interval: Option<Duration>,
        mut shutdown: watch::Receiver<bool>,
    ) {
        self.probe_initial_version().await;
        let Some(interval) = interval else {
            return;
        };
        if sleep_or_shutdown(SETTLE_DELAY, &mut shutdown, None).await {
            return;
        }
        loop {
            if *shutdown.borrow() {
                return;
            }
            self.collect_retired();
            let decision = self.maintenance_decision(interval);
            match decision {
                MaintenanceDecision::Skip => {
                    if sleep_or_shutdown(interval, &mut shutdown, Some(&self.wake_maintenance))
                        .await
                    {
                        return;
                    }
                }
                MaintenanceDecision::Wait(delay) => {
                    if sleep_or_shutdown(delay, &mut shutdown, Some(&self.wake_maintenance)).await {
                        return;
                    }
                }
                MaintenanceDecision::RunNow => {
                    let result = self.run_background_update().await;
                    let next_delay = match result {
                        Ok(_) => interval,
                        Err(UpdateError::Refused(_)) => interval,
                        Err(UpdateError::Failed(_)) => {
                            let failures = self.state.lock().unwrap().receipt.consecutive_failures;
                            backoff_with_jitter(failures)
                        }
                    };
                    if sleep_or_shutdown(next_delay, &mut shutdown, Some(&self.wake_maintenance))
                        .await
                    {
                        return;
                    }
                }
            }
        }
    }

    fn maintenance_decision(&self, interval: Duration) -> MaintenanceDecision {
        let st = self.state.lock().unwrap();
        let eligible = match &st.selection {
            Selection::Managed(_) | Selection::External { .. } => true,
            Selection::Missing => st.receipt.enrolled,
            Selection::Override { .. } | Selection::InvalidOverride => false,
        };
        if !eligible {
            return MaintenanceDecision::Skip;
        }
        let Some(last) = st.receipt.last_checked_at_ms else {
            return MaintenanceDecision::RunNow;
        };
        let now = (self.clock)();
        let interval_ms = interval.as_millis().min(u64::MAX as u128) as u64;
        let elapsed_ms = now.saturating_sub(last);
        if elapsed_ms >= interval_ms {
            MaintenanceDecision::RunNow
        } else {
            MaintenanceDecision::Wait(Duration::from_millis(interval_ms - elapsed_ms))
        }
    }

    async fn run_single_flight(
        &self,
        trigger: UpdateTrigger,
    ) -> std::result::Result<UpdateOutcome, UpdateError> {
        loop {
            let existing_rx = self.state.lock().unwrap().in_flight.clone();
            if let Some(mut rx) = existing_rx {
                loop {
                    if let Some(res) = rx.borrow().clone() {
                        return res;
                    }
                    if rx.changed().await.is_err() {
                        break;
                    }
                }
                continue;
            }

            let _op = self.op_lock.lock().await;

            let setup = {
                let mut st = self.state.lock().unwrap();
                match (&st.selection, trigger) {
                    (
                        Selection::Override { .. }
                        | Selection::Managed(_)
                        | Selection::External { .. },
                        UpdateTrigger::Install,
                    ) => {
                        return Ok(UpdateOutcome::UpToDate {
                            version: st.selection.version(),
                        });
                    }
                    (Selection::Override { .. }, _) => {
                        return Err(UpdateError::Refused(
                            "Boat CLI is managed by SAIL_BOAT_BIN and cannot be updated automatically."
                                .to_owned(),
                        ));
                    }
                    (Selection::InvalidOverride, _) => {
                        return Err(UpdateError::Refused(
                            "SAIL_BOAT_BIN does not point to an executable Boat CLI.".to_owned(),
                        ));
                    }
                    (Selection::Missing, UpdateTrigger::Manual) => {
                        return Err(UpdateError::Refused(
                            "Boat CLI is not installed yet. Sign in to Boat to install it."
                                .to_owned(),
                        ));
                    }
                    (Selection::Missing, UpdateTrigger::Background) if !st.receipt.enrolled => {
                        return Err(UpdateError::Refused(
                            "Boat CLI is not installed.".to_owned(),
                        ));
                    }
                    _ => {}
                }
                let prior = st.update.clone();
                let (tx, rx) = watch::channel(None);
                st.in_flight = Some(rx);
                st.update = BoatCliUpdateState::Updating;
                (st.selection.clone(), prior, tx)
            };
            let (selection_snapshot, prior_update, tx) = setup;
            self.notify_change();

            let guard = TransactionGuard {
                manager: self,
                tx: Some(tx),
                prior_update,
                completed: false,
            };

            let outcome = match self.execute_update(selection_snapshot).await {
                Ok(outcome) => {
                    let next_update = match &outcome {
                        UpdateOutcome::UpToDate { .. } => BoatCliUpdateState::UpToDate,
                        UpdateOutcome::Updated { previous_version, .. } => {
                            BoatCliUpdateState::Updated {
                                previous_version: previous_version.clone(),
                            }
                        }
                    };
                    guard.complete(Ok(outcome.clone()), next_update);
                    self.wake_maintenance.notify_one();
                    Ok(outcome)
                }
                Err(raw_err) => {
                    tracing::warn!("Boat CLI update failed: {raw_err:#}");
                    let sanitized = sanitize_error(&raw_err);
                    self.record_failure();
                    guard.complete(
                        Err(UpdateError::Failed(sanitized.clone())),
                        BoatCliUpdateState::Failed {
                            message: sanitized.clone(),
                        },
                    );
                    Err(UpdateError::Failed(sanitized))
                }
            };
            self.collect_retired();
            return outcome;
        }
    }

    async fn execute_update(&self, selection: Selection) -> Result<UpdateOutcome> {
        let cli_dir = self
            .cli_dir
            .as_deref()
            .ok_or_else(|| anyhow!("Boat CLI directory is not configured"))?;

        if let Selection::Managed(current_gen) = &selection {
            match self.try_self_update_managed(cli_dir, current_gen).await? {
                Some(outcome) => return Ok(outcome),
                None => {}
            }
        }

        self.download_and_promote(cli_dir, &selection).await
    }

    async fn try_self_update_managed(
        &self,
        cli_dir: &Path,
        current_gen: &Arc<Generation>,
    ) -> Result<Option<UpdateOutcome>> {
        let new_id = generate_generation_id();
        let staging_dir = cli_dir.join("staging").join(&new_id);
        std::fs::create_dir_all(&staging_dir)
            .with_context(|| format!("creating staging dir {}", staging_dir.display()))?;
        let mut staging_guard = StagingDirGuard::new(staging_dir.clone());
        let staged_bin = staging_dir.join(EXE_NAME);

        match std::fs::copy(&current_gen.bin, &staged_bin) {
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                // Active generation vanished on disk; fall through to download repair.
                return Ok(None);
            }
            Err(err) => {
                return Err(err).with_context(|| {
                    format!(
                        "copying {} to {}",
                        current_gen.bin.display(),
                        staged_bin.display()
                    )
                });
            }
        }
        set_executable(&staged_bin)?;

        let (ok, stdout, stderr) = run_boat_raw(
            &staged_bin,
            &["--json", "self-update"],
            SELF_UPDATE_TIMEOUT,
        )
        .await?;

        match parse_self_update(ok, &stdout, &stderr)? {
            SelfUpdateOutcome::Unsupported => Ok(None),
            SelfUpdateOutcome::UpToDate => {
                let mut version = current_gen.version();
                if version.is_none()
                    && let Ok(probed) = probe_version(&current_gen.bin).await
                {
                    current_gen.set_version_if_empty(probed.clone());
                    version = Some(probed);
                }
                let now = (self.clock)();
                let receipt = {
                    let mut st = self.state.lock().unwrap();
                    st.receipt.last_checked_at_ms = Some(now);
                    st.receipt.consecutive_failures = 0;
                    st.receipt.clone()
                };
                persist_receipt(cli_dir, &receipt)?;
                Ok(Some(UpdateOutcome::UpToDate { version }))
            }
            SelfUpdateOutcome::Updated { .. } => {
                ensure_regular_file(&staged_bin)?;
                set_executable(&staged_bin)?;
                let probed_version = probe_version(&staged_bin)
                    .await
                    .context("verifying updated Boat CLI")?;
                let previous_version = match current_gen.version() {
                    Some(v) => Some(v),
                    None => probe_version(&current_gen.bin).await.ok(),
                };
                let new_gen = promote_generation(
                    cli_dir,
                    &mut staging_guard,
                    new_id,
                    probed_version.clone(),
                )?;
                let now = (self.clock)();
                let receipt = {
                    let mut st = self.state.lock().unwrap();
                    st.receipt.previous_id = Some(current_gen.id.clone());
                    st.receipt.active_id = Some(new_gen.id.clone());
                    st.receipt.enrolled = true;
                    st.receipt.last_checked_at_ms = Some(now);
                    st.receipt.consecutive_failures = 0;
                    st.receipt.clone()
                };
                persist_receipt(cli_dir, &receipt)?;
                {
                    let mut st = self.state.lock().unwrap();
                    if let Some(older) = st.previous_gen.take() {
                        st.retired.push(older);
                    }
                    st.previous_gen = Some(current_gen.clone());
                    st.selection = Selection::Managed(new_gen);
                }
                Ok(Some(UpdateOutcome::Updated {
                    version: Some(probed_version),
                    previous_version,
                }))
            }
        }
    }

    async fn download_and_promote(
        &self,
        cli_dir: &Path,
        prior_selection: &Selection,
    ) -> Result<UpdateOutcome> {
        let platform = match self.discovery.platform {
            Some(p) => p,
            None => platform_id()?,
        };
        let asset = asset_name(platform);
        let base = self.discovery.download_base_url.trim_end_matches('/');
        let checksum_url = format!(
            "{base}/api/boat/cli/download?platform={platform}&channel=prod&integrity=sha256"
        );
        let binary_url = format!("{base}/api/boat/cli/download?platform={platform}&channel=prod");

        let client = reqwest::Client::builder()
            .timeout(DOWNLOAD_TIMEOUT)
            .build()
            .context("building HTTP client for Boat CLI download")?;

        let sums_resp = client
            .get(&checksum_url)
            .send()
            .await
            .context("network error fetching Boat CLI checksums")?;
        if !sums_resp.status().is_success() {
            bail!(
                "network error: checksum endpoint returned HTTP {}",
                sums_resp.status()
            );
        }
        let sums_text = sums_resp
            .text()
            .await
            .context("network error reading Boat CLI checksums")?;
        let expected_sha256 = parse_sha256sums(&sums_text, &asset)?;

        let bin_resp = client
            .get(&binary_url)
            .send()
            .await
            .context("network error downloading Boat CLI")?;
        if !bin_resp.status().is_success() {
            bail!(
                "network error: download endpoint returned HTTP {}",
                bin_resp.status()
            );
        }
        let bytes = bin_resp
            .bytes()
            .await
            .context("network error reading Boat CLI binary")?;

        let actual_sha256 = sha256_hex(&bytes);
        if actual_sha256 != expected_sha256 {
            bail!("checksum mismatch for {asset}");
        }

        let new_id = generate_generation_id();
        let staging_dir = cli_dir.join("staging").join(&new_id);
        std::fs::create_dir_all(&staging_dir)
            .with_context(|| format!("creating staging dir {}", staging_dir.display()))?;
        let mut staging_guard = StagingDirGuard::new(staging_dir.clone());
        let staged_bin = staging_dir.join(EXE_NAME);
        std::fs::write(&staged_bin, &bytes)
            .with_context(|| format!("writing staged binary {}", staged_bin.display()))?;
        set_executable(&staged_bin)?;

        let probed_version = probe_version(&staged_bin)
            .await
            .context("verifying downloaded Boat CLI")?;

        let previous_version = match prior_selection {
            Selection::External { origin, path, version } => {
                let ext_version = match version {
                    Some(v) => Some(v.clone()),
                    None => probe_version(path).await.ok(),
                };
                if let Some(ext_ver) = &ext_version
                    && compare_semver(ext_ver, &probed_version) == Some(Ordering::Greater)
                {
                    let now = (self.clock)();
                    let receipt = {
                        let mut st = self.state.lock().unwrap();
                        st.selection = Selection::External {
                            origin: *origin,
                            path: path.clone(),
                            version: Some(ext_ver.clone()),
                        };
                        st.receipt.last_checked_at_ms = Some(now);
                        st.receipt.consecutive_failures = 0;
                        st.receipt.clone()
                    };
                    persist_receipt(cli_dir, &receipt)?;
                    return Ok(UpdateOutcome::UpToDate {
                        version: Some(ext_ver.clone()),
                    });
                }
                ext_version
            }
            Selection::Managed(generation) => generation.version(),
            _ => None,
        };

        let new_gen = promote_generation(
            cli_dir,
            &mut staging_guard,
            new_id,
            probed_version.clone(),
        )?;

        let old_managed = match prior_selection {
            Selection::Managed(generation) => Some(generation.clone()),
            _ => None,
        };
        let now = (self.clock)();
        let receipt = {
            let mut st = self.state.lock().unwrap();
            st.receipt.previous_id = old_managed.as_ref().map(|g| g.id.clone());
            st.receipt.active_id = Some(new_gen.id.clone());
            st.receipt.enrolled = true;
            st.receipt.last_checked_at_ms = Some(now);
            st.receipt.consecutive_failures = 0;
            st.receipt.clone()
        };
        persist_receipt(cli_dir, &receipt)?;

        {
            let mut st = self.state.lock().unwrap();
            if let Some(old_gen) = old_managed {
                if let Some(older) = st.previous_gen.take() {
                    st.retired.push(older);
                }
                st.previous_gen = Some(old_gen);
            }
            st.selection = Selection::Managed(new_gen);
        }

        if previous_version.as_deref() == Some(probed_version.as_str()) {
            Ok(UpdateOutcome::UpToDate {
                version: Some(probed_version),
            })
        } else {
            Ok(UpdateOutcome::Updated {
                version: Some(probed_version),
                previous_version,
            })
        }
    }

    fn record_failure(&self) {
        let receipt = {
            let mut st = self.state.lock().unwrap();
            st.receipt.consecutive_failures = st.receipt.consecutive_failures.saturating_add(1);
            st.receipt.clone()
        };
        if let Some(cli_dir) = self.cli_dir.as_deref()
            && let Err(e) = persist_receipt(cli_dir, &receipt)
        {
            tracing::warn!("persisting Boat CLI receipt after failure: {e:#}");
        }
    }

    pub(crate) fn collect_retired(&self) {
        let mut to_delete = Vec::new();
        let keep_ids: HashSet<String>;
        {
            let mut st = self.state.lock().unwrap();
            let mut still_leased = Vec::new();
            for generation in st.retired.drain(..) {
                if Arc::strong_count(&generation) == 1 {
                    to_delete.push(generation.dir.clone());
                } else {
                    still_leased.push(generation);
                }
            }
            st.retired = still_leased;

            let mut ids = HashSet::new();
            if let Selection::Managed(ref g) = st.selection {
                ids.insert(g.id.clone());
            }
            if let Some(ref g) = st.previous_gen {
                ids.insert(g.id.clone());
            }
            for g in &st.retired {
                ids.insert(g.id.clone());
            }
            if let Some(ref id) = st.receipt.active_id {
                ids.insert(id.clone());
            }
            if let Some(ref id) = st.receipt.previous_id {
                ids.insert(id.clone());
            }
            keep_ids = ids;
        }
        for dir in to_delete {
            let _ = std::fs::remove_dir_all(&dir);
        }
        if let Some(cli_dir) = self.cli_dir.as_deref() {
            let gens_dir = cli_dir.join("generations");
            if let Ok(entries) = std::fs::read_dir(&gens_dir) {
                for entry in entries.flatten() {
                    let name = entry.file_name();
                    let Some(name_str) = name.to_str() else { continue };
                    if !keep_ids.contains(name_str) {
                        let _ = std::fs::remove_dir_all(entry.path());
                    }
                }
            }
        }
    }

    fn notify_change(&self) {
        (self.on_change)();
    }
}

enum MaintenanceDecision {
    Skip,
    Wait(Duration),
    RunNow,
}

struct TransactionGuard<'a> {
    manager: &'a Manager,
    tx: Option<watch::Sender<Option<InFlightResult>>>,
    prior_update: BoatCliUpdateState,
    completed: bool,
}

impl TransactionGuard<'_> {
    fn complete(mut self, result: InFlightResult, next_update: BoatCliUpdateState) {
        self.completed = true;
        {
            let mut st = self.manager.state.lock().unwrap();
            st.in_flight = None;
            st.update = next_update;
        }
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Some(result));
        }
        self.manager.notify_change();
    }
}

impl Drop for TransactionGuard<'_> {
    fn drop(&mut self) {
        if self.completed {
            return;
        }
        let restored = match &self.prior_update {
            BoatCliUpdateState::Updating => BoatCliUpdateState::Idle,
            other => other.clone(),
        };
        {
            let mut st = self.manager.state.lock().unwrap();
            st.in_flight = None;
            st.update = restored;
        }
        drop(self.tx.take());
        self.manager.notify_change();
    }
}

struct StagingDirGuard {
    dir: PathBuf,
    active: bool,
}

impl StagingDirGuard {
    fn new(dir: PathBuf) -> Self {
        Self { dir, active: true }
    }

    fn disarm(&mut self) {
        self.active = false;
    }
}

impl Drop for StagingDirGuard {
    fn drop(&mut self) {
        if self.active {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

fn promote_generation(
    cli_dir: &Path,
    staging_guard: &mut StagingDirGuard,
    id: String,
    version: String,
) -> Result<Arc<Generation>> {
    let gens_dir = cli_dir.join("generations");
    std::fs::create_dir_all(&gens_dir)
        .with_context(|| format!("creating {}", gens_dir.display()))?;
    let final_dir = gens_dir.join(&id);
    std::fs::rename(&staging_guard.dir, &final_dir).with_context(|| {
        format!(
            "promoting {} to {}",
            staging_guard.dir.display(),
            final_dir.display()
        )
    })?;
    staging_guard.disarm();
    let bin = final_dir.join(EXE_NAME);
    Ok(Arc::new(Generation {
        id,
        dir: final_dir,
        bin,
        version: Mutex::new(Some(version)),
    }))
}

fn resolve_initial(
    cli_dir: Option<&Path>,
    receipt: &CliReceipt,
    discovery: &DiscoveryConfig,
) -> (Selection, Option<Arc<Generation>>) {
    if let Some(raw_override) = &discovery.override_bin {
        return match which::which(raw_override) {
            Ok(path) => (Selection::Override { path, version: None }, None),
            Err(_) => (Selection::InvalidOverride, None),
        };
    }

    if let Some(cli_dir) = cli_dir {
        let active = receipt
            .active_id
            .as_deref()
            .and_then(|id| load_generation(cli_dir, id));
        let previous = receipt
            .previous_id
            .as_deref()
            .and_then(|id| load_generation(cli_dir, id));

        if let Some(active_gen) = active {
            return (Selection::Managed(active_gen), previous);
        }
        if let Some(prev_gen) = previous {
            return (Selection::Managed(prev_gen), None);
        }
    }

    if let Some(ascii) = &discovery.ascii_bin
        && is_executable_file(ascii)
    {
        return (
            Selection::External {
                origin: ExternalOrigin::AsciiBin,
                path: ascii.clone(),
                version: None,
            },
            None,
        );
    }

    if let Some(path_bin) = &discovery.path_bin
        && is_executable_file(path_bin)
    {
        return (
            Selection::External {
                origin: ExternalOrigin::Path,
                path: path_bin.clone(),
                version: None,
            },
            None,
        );
    }

    (Selection::Missing, None)
}

fn load_generation(cli_dir: &Path, id: &str) -> Option<Arc<Generation>> {
    if !is_valid_generation_id(id) {
        return None;
    }
    let dir = cli_dir.join("generations").join(id);
    let bin = dir.join(EXE_NAME);
    if !is_regular_executable(&bin) {
        return None;
    }
    Some(Arc::new(Generation {
        id: id.to_owned(),
        dir,
        bin,
        version: Mutex::new(None),
    }))
}

fn load_receipt(cli_dir: &Path) -> Result<CliReceipt> {
    let path = cli_dir.join("state.json");
    let raw = std::fs::read_to_string(&path)?;
    Ok(serde_json::from_str(&raw)?)
}

fn persist_receipt(cli_dir: &Path, receipt: &CliReceipt) -> Result<()> {
    std::fs::create_dir_all(cli_dir)
        .with_context(|| format!("creating {}", cli_dir.display()))?;
    let path = cli_dir.join("state.json");
    let bytes = serde_json::to_vec_pretty(receipt)?;
    let mut tmp = tempfile::NamedTempFile::new_in(cli_dir)
        .with_context(|| format!("creating temporary receipt in {}", cli_dir.display()))?;
    tmp.write_all(&bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(&path)
        .map_err(|e| e.error)
        .with_context(|| format!("persisting {}", path.display()))?;
    Ok(())
}

fn cleanup_stale_staging(cli_dir: &Path) {
    let staging = cli_dir.join("staging");
    if let Ok(entries) = std::fs::read_dir(&staging) {
        for entry in entries.flatten() {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

fn is_valid_generation_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn generate_generation_id() -> String {
    let mut bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn ensure_regular_file(path: &Path) -> Result<()> {
    let meta = std::fs::symlink_metadata(path)
        .with_context(|| format!("inspecting {}", path.display()))?;
    anyhow::ensure!(
        meta.file_type().is_file(),
        "expected regular file at {}",
        path.display()
    );
    Ok(())
}

fn is_regular_executable(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.file_type().is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn set_executable(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
            .with_context(|| format!("setting executable mode on {}", path.display()))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

pub(super) fn is_spawn_busy(err: &std::io::Error) -> bool {
    if err.kind() == std::io::ErrorKind::ExecutableFileBusy {
        return true;
    }
    #[cfg(windows)]
    if err.kind() == std::io::ErrorKind::PermissionDenied
        || matches!(err.raw_os_error(), Some(5 | 32))
    {
        return true;
    }
    false
}

async fn run_boat_raw(
    bin: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<(bool, String, String)> {
    let deadline = tokio::time::Instant::now() + timeout;
    let busy_deadline = std::cmp::min(deadline, tokio::time::Instant::now() + SPAWN_BUSY_RETRY_CAP);
    let out = loop {
        let mut cmd = command(bin);
        cmd.args(args)
            .env("BOAT_NO_UPDATE", "1")
            .kill_on_drop(true);
        match tokio::time::timeout_at(deadline, cmd.output()).await {
            Ok(Ok(out)) => break out,
            Ok(Err(err)) if is_spawn_busy(&err) && tokio::time::Instant::now() < busy_deadline => {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            Ok(Err(err)) => return Err(err).context("spawning boat CLI"),
            Err(_) => bail!("boat CLI command timed out"),
        }
    };
    Ok((
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    ))
}

async fn probe_version(bin: &Path) -> Result<String> {
    let (ok, stdout, stderr) = run_boat_raw(bin, &["--version"], VERSION_PROBE_TIMEOUT).await?;
    anyhow::ensure!(
        ok,
        "boat --version failed: {}",
        if stderr.trim().is_empty() { stdout.trim() } else { stderr.trim() }
    );
    parse_version(&stdout).ok_or_else(|| anyhow!("could not parse boat --version output: {stdout}"))
}

#[derive(Debug, PartialEq, Eq)]
enum SelfUpdateOutcome {
    UpToDate,
    Updated { version: Option<String> },
    Unsupported,
}

fn parse_self_update(ok: bool, stdout: &str, stderr: &str) -> Result<SelfUpdateOutcome> {
    if ok {
        let line = stdout
            .lines()
            .rev()
            .find(|l| l.trim_start().starts_with('{'))
            .ok_or_else(|| anyhow!("boat self-update printed no JSON"))?;
        let value: Value = serde_json::from_str(line).context("parsing boat self-update JSON")?;
        return match value["event"].as_str() {
            Some("up_to_date") => Ok(SelfUpdateOutcome::UpToDate),
            Some("updated") => Ok(SelfUpdateOutcome::Updated {
                version: value["version"].as_str().map(str::to_owned),
            }),
            other => bail!("unexpected boat self-update event: {other:?}"),
        };
    }

    let combined = format!("{stderr}\n{stdout}").to_ascii_lowercase();
    let is_unsupported = [
        "unrecognized subcommand",
        "unknown subcommand",
        "unknown command",
        "unrecognized command",
        "no such subcommand",
        "invalid subcommand",
        "\"unknown_command\"",
        "\"unsupported\"",
    ]
    .iter()
    .any(|needle| combined.contains(needle));

    if is_unsupported {
        return Ok(SelfUpdateOutcome::Unsupported);
    }

    let detail = if stderr.trim().is_empty() {
        stdout.trim()
    } else {
        stderr.trim()
    };
    bail!("boat self-update failed: {detail}")
}

fn parse_version(stdout: &str) -> Option<String> {
    let line = stdout.lines().map(str::trim).find(|l| !l.is_empty())?;
    let rest = if let Some(after) = line.strip_prefix("boat").or_else(|| line.strip_prefix("BOAT"))
    {
        if after.is_empty() || after.starts_with(char::is_whitespace) {
            after.trim_start()
        } else {
            line
        }
    } else {
        line
    };
    let token = rest.split_whitespace().next()?;
    let version = token.strip_prefix('v').unwrap_or(token);
    parse_semver(version)?;
    Some(version.to_owned())
}

#[derive(Debug, PartialEq, Eq)]
struct Semver<'a> {
    major: u64,
    minor: u64,
    patch: u64,
    pre: Option<&'a str>,
}

fn parse_semver(input: &str) -> Option<Semver<'_>> {
    let without_build = input.split_once('+').map_or(input, |(core, _)| core);
    let (core, pre) = match without_build.split_once('-') {
        Some((c, p)) if !p.is_empty() => (c, Some(p)),
        Some(_) => return None,
        None => (without_build, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    if let Some(p) = pre
        && p.split('.').any(|seg| {
            seg.is_empty() || !seg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return None;
    }
    Some(Semver { major, minor, patch, pre })
}

fn compare_semver(a: &str, b: &str) -> Option<Ordering> {
    let a = parse_semver(a)?;
    let b = parse_semver(b)?;
    let base = (a.major, a.minor, a.patch).cmp(&(b.major, b.minor, b.patch));
    if base != Ordering::Equal {
        return Some(base);
    }
    Some(match (a.pre, b.pre) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(ap), Some(bp)) => {
            let mut ai = ap.split('.');
            let mut bi = bp.split('.');
            loop {
                match (ai.next(), bi.next()) {
                    (None, None) => break Ordering::Equal,
                    (None, Some(_)) => break Ordering::Less,
                    (Some(_), None) => break Ordering::Greater,
                    (Some(x), Some(y)) => {
                        let ord = match (x.parse::<u64>(), y.parse::<u64>()) {
                            (Ok(xn), Ok(yn)) => xn.cmp(&yn),
                            (Ok(_), Err(_)) => Ordering::Less,
                            (Err(_), Ok(_)) => Ordering::Greater,
                            (Err(_), Err(_)) => x.cmp(y),
                        };
                        if ord != Ordering::Equal {
                            break ord;
                        }
                    }
                }
            }
        }
    })
}

fn platform_id() -> Result<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Ok("darwin-arm64"),
        ("macos", "x86_64") => Ok("darwin-x64"),
        ("linux", "aarch64") => Ok("linux-arm64"),
        ("linux", "x86_64") => Ok("linux-x64"),
        ("windows", "x86_64") => Ok("windows-x64"),
        (os, arch) => bail!("unsupported platform: {os}-{arch}"),
    }
}

fn asset_name(platform: &str) -> String {
    if platform.starts_with("windows-") {
        format!("boat-{platform}.exe")
    } else {
        format!("boat-{platform}")
    }
}

fn parse_sha256sums(contents: &str, asset: &str) -> Result<String> {
    let mut matched: Option<String> = None;
    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let mut split = line.split_whitespace();
        let Some(hash) = split.next() else { continue };
        let Some(raw_name) = split.next() else { continue };
        if split.next().is_some() {
            continue;
        }
        let name = raw_name
            .strip_prefix('*')
            .unwrap_or(raw_name)
            .strip_prefix("./")
            .unwrap_or_else(|| raw_name.strip_prefix('*').unwrap_or(raw_name));
        if name != asset {
            continue;
        }
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            bail!("checksum integrity error: invalid SHA-256 entry for {asset}");
        }
        if matched.is_some() {
            bail!("checksum integrity error: duplicate SHA-256 entries for {asset}");
        }
        matched = Some(hash.to_ascii_lowercase());
    }
    matched.ok_or_else(|| anyhow!("checksum integrity error: no SHA-256 entry for {asset}"))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn sanitize_error(err: &anyhow::Error) -> String {
    let text = format!("{err:#}").to_ascii_lowercase();
    if text.contains("timed out") || text.contains("timeout") {
        "Boat CLI update timed out.".to_owned()
    } else if text.contains("checksum") || text.contains("integrity") {
        "Downloaded Boat CLI failed integrity verification.".to_owned()
    } else if text.contains("unsupported platform") {
        "Automatic Boat CLI downloads are not available for this platform.".to_owned()
    } else if text.contains("verifying updated") || text.contains("verifying downloaded") {
        "Updated Boat CLI failed verification.".to_owned()
    } else if text.contains("network error")
        || text.contains("dns")
        || text.contains("connection refused")
        || text.contains("error sending request")
    {
        "Could not reach boat.dev to check for Boat CLI updates.".to_owned()
    } else {
        "Could not update the Boat CLI.".to_owned()
    }
}

fn backoff_with_jitter(consecutive_failures: u32) -> Duration {
    let idx = consecutive_failures
        .saturating_sub(1)
        .min((BACKOFF_STEPS_SECS.len() - 1) as u32) as usize;
    let base_ms = BACKOFF_STEPS_SECS[idx] * 1000;
    let jitter_cap = (base_ms / 10).max(1);
    let jitter = rand::random::<u64>() % jitter_cap;
    Duration::from_millis(base_ms + jitter)
}

async fn sleep_or_shutdown(
    duration: Duration,
    shutdown: &mut watch::Receiver<bool>,
    wake: Option<&Notify>,
) -> bool {
    let sleep = tokio::time::sleep(duration);
    match wake {
        Some(notify) => {
            tokio::select! {
                _ = sleep => false,
                _ = notify.notified() => *shutdown.borrow(),
                _ = shutdown.changed() => *shutdown.borrow(),
            }
        }
        None => {
            tokio::select! {
                _ = sleep => false,
                _ = shutdown.changed() => *shutdown.borrow(),
            }
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{extract::Query, routing::get, Router};
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering as AtomicOrdering};

    #[test]
    fn parses_version_strings() {
        assert_eq!(parse_version("boat 1.0.111\n"), Some("1.0.111".into()));
        assert_eq!(parse_version("boat v1.2.3-rc.1+abc\n"), Some("1.2.3-rc.1+abc".into()));
        assert_eq!(parse_version("1.0.0-fake\n"), Some("1.0.0-fake".into()));
        assert_eq!(parse_version("boat 1.0.111 (extra)"), Some("1.0.111".into()));
        assert_eq!(parse_version(""), None);
        assert_eq!(parse_version("boat notaversion"), None);
    }

    #[test]
    fn compares_semver_correctly() {
        assert_eq!(compare_semver("1.0.111", "1.0.110"), Some(Ordering::Greater));
        assert_eq!(compare_semver("1.0.110", "1.0.111"), Some(Ordering::Less));
        assert_eq!(compare_semver("1.0.111", "1.0.111"), Some(Ordering::Equal));
        assert_eq!(compare_semver("1.0.0", "1.0.0-beta.1"), Some(Ordering::Greater));
        assert_eq!(compare_semver("1.0.0-beta.2", "1.0.0-beta.10"), Some(Ordering::Less));
        assert_eq!(compare_semver("1.0.0-1", "1.0.0-alpha"), Some(Ordering::Less));
        assert_eq!(compare_semver("1.0.0+build1", "1.0.0+build2"), Some(Ordering::Equal));
    }

    #[test]
    fn parses_self_update_responses() {
        assert_eq!(
            parse_self_update(true, "{\"event\":\"up_to_date\"}\n", "").unwrap(),
            SelfUpdateOutcome::UpToDate
        );
        assert_eq!(
            parse_self_update(
                true,
                "checking...\n{\"event\":\"updated\",\"version\":\"1.0.111\"}\n",
                ""
            )
            .unwrap(),
            SelfUpdateOutcome::Updated { version: Some("1.0.111".into()) }
        );
        assert_eq!(
            parse_self_update(false, "", "error: unrecognized subcommand 'self-update'").unwrap(),
            SelfUpdateOutcome::Unsupported
        );
        assert_eq!(
            parse_self_update(false, "", "{\"code\":\"unknown_command\",\"error\":\"nope\"}")
                .unwrap(),
            SelfUpdateOutcome::Unsupported
        );
        assert!(parse_self_update(false, "", "connection reset by peer").is_err());
    }

    #[test]
    fn validates_sha256sums_strictly() {
        let valid_hash = "a".repeat(64);
        let sums = format!(
            "{valid_hash}  boat-darwin-arm64\n{}  boat-linux-x64\n",
            "b".repeat(64)
        );
        assert_eq!(parse_sha256sums(&sums, "boat-darwin-arm64").unwrap(), valid_hash);

        let with_star = format!("{} *./boat-windows-x64.exe\n", "C".repeat(64));
        assert_eq!(
            parse_sha256sums(&with_star, "boat-windows-x64.exe").unwrap(),
            "c".repeat(64)
        );

        assert!(parse_sha256sums(&sums, "boat-missing").is_err());
        let duplicate = format!("{valid_hash}  boat-darwin-arm64\n{valid_hash}  boat-darwin-arm64\n");
        assert!(parse_sha256sums(&duplicate, "boat-darwin-arm64").is_err());
        let short = "abcd  boat-darwin-arm64\n";
        assert!(parse_sha256sums(short, "boat-darwin-arm64").is_err());
    }

    #[test]
    fn validates_generation_ids() {
        assert!(is_valid_generation_id("0123456789abcdef"));
        assert!(!is_valid_generation_id(""));
        assert!(!is_valid_generation_id("../evil"));
        assert!(!is_valid_generation_id("abc/def"));
        assert!(!is_valid_generation_id("zzzz"));
    }

    #[cfg(unix)]
    mod unix_tests {
        use super::*;
        use std::os::unix::fs::PermissionsExt;

        fn write_script(path: &Path, content: &str) {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(path, content).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        fn make_version_script(version: &str, self_update_body: &str) -> String {
            format!(
                r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  echo "boat {version}"
  exit 0
fi
[ "$1" = "--json" ] && shift
case "$1" in
  self-update)
    {self_update_body}
    ;;
  *)
    echo '{{"ok":true}}'
    ;;
esac
"#
            )
        }

        async fn spawn_download_server(
            binary_bytes: Vec<u8>,
            checksum_override: Option<String>,
            hits: Arc<AtomicUsize>,
            delay: Duration,
        ) -> String {
            let platform = platform_id().unwrap();
            let asset = asset_name(platform);
            let sum = checksum_override.unwrap_or_else(|| sha256_hex(&binary_bytes));
            let sums_body = format!("{sum}  {asset}\n");
            let binary = Arc::new(binary_bytes);
            let app = Router::new().route(
                "/api/boat/cli/download",
                get(move |Query(params): Query<HashMap<String, String>>| {
                    let binary = binary.clone();
                    let sums_body = sums_body.clone();
                    let hits = hits.clone();
                    async move {
                        if !delay.is_zero() {
                            tokio::time::sleep(delay).await;
                        }
                        if params.get("integrity").map(String::as_str) == Some("sha256") {
                            sums_body.into_bytes()
                        } else {
                            hits.fetch_add(1, AtomicOrdering::SeqCst);
                            (*binary).clone()
                        }
                    }
                }),
            );
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
            let port = listener.local_addr().unwrap().port();
            tokio::spawn(async move {
                let _ = axum::serve(listener, app).await;
            });
            format!("http://127.0.0.1:{port}")
        }

        #[test]
        fn resolver_priority_and_previous_fallback() {
            let dir = tempfile::tempdir().unwrap();
            let override_bin = dir.path().join("override-boat");
            let ascii_bin = dir.path().join("ascii-boat");
            let path_bin = dir.path().join("path-boat");
            write_script(&override_bin, &make_version_script("1.0.1", ""));
            write_script(&ascii_bin, &make_version_script("1.0.2", ""));
            write_script(&path_bin, &make_version_script("1.0.3", ""));

            let mgr = Manager::new_for_test(
                dir.path(),
                DiscoveryConfig {
                    override_bin: Some(dir.path().join("missing-override").into_os_string()),
                    ascii_bin: Some(ascii_bin.clone()),
                    path_bin: Some(path_bin.clone()),
                    download_base_url: DEFAULT_DOWNLOAD_BASE_URL.to_owned(),
                    platform: None,
                },
                Arc::new(|| 1000),
                Arc::new(|| {}),
            );
            assert_eq!(mgr.status().management, BoatCliManagement::InvalidOverride);
            assert!(!mgr.is_available());

            let mgr = Manager::new_for_test(
                dir.path(),
                DiscoveryConfig {
                    override_bin: Some(override_bin.clone().into_os_string()),
                    ascii_bin: Some(ascii_bin.clone()),
                    path_bin: Some(path_bin.clone()),
                    download_base_url: DEFAULT_DOWNLOAD_BASE_URL.to_owned(),
                    platform: None,
                },
                Arc::new(|| 1000),
                Arc::new(|| {}),
            );
            assert_eq!(mgr.status().management, BoatCliManagement::Override);
            assert_eq!(mgr.acquire_lease().unwrap().path(), override_bin.as_path());

            let cli_dir = dir.path().join("cli");
            let prev_bin = cli_dir.join("generations").join("aaaa1111").join("boat");
            write_script(&prev_bin, &make_version_script("1.0.9", ""));
            persist_receipt(
                &cli_dir,
                &CliReceipt {
                    active_id: Some("deadbeef".into()),
                    previous_id: Some("aaaa1111".into()),
                    enrolled: true,
                    last_checked_at_ms: Some(100),
                    consecutive_failures: 0,
                },
            )
            .unwrap();
            let mgr = Manager::new_for_test(
                dir.path(),
                DiscoveryConfig {
                    override_bin: None,
                    ascii_bin: Some(ascii_bin.clone()),
                    path_bin: Some(path_bin.clone()),
                    download_base_url: DEFAULT_DOWNLOAD_BASE_URL.to_owned(),
                    platform: None,
                },
                Arc::new(|| 1000),
                Arc::new(|| {}),
            );
            assert_eq!(mgr.status().management, BoatCliManagement::Managed);
            assert_eq!(mgr.acquire_lease().unwrap().path(), prev_bin.as_path());

            let sym_dir = cli_dir.join("generations").join("bbbb2222");
            std::fs::create_dir_all(&sym_dir).unwrap();
            std::os::unix::fs::symlink(&ascii_bin, sym_dir.join("boat")).unwrap();
            persist_receipt(
                &cli_dir,
                &CliReceipt {
                    active_id: Some("bbbb2222".into()),
                    previous_id: None,
                    enrolled: true,
                    last_checked_at_ms: None,
                    consecutive_failures: 0,
                },
            )
            .unwrap();
            let mgr = Manager::new_for_test(
                dir.path(),
                DiscoveryConfig {
                    override_bin: None,
                    ascii_bin: Some(ascii_bin.clone()),
                    path_bin: Some(path_bin.clone()),
                    download_base_url: DEFAULT_DOWNLOAD_BASE_URL.to_owned(),
                    platform: None,
                },
                Arc::new(|| 1000),
                Arc::new(|| {}),
            );
            assert_eq!(mgr.status().management, BoatCliManagement::External);
            assert_eq!(mgr.acquire_lease().unwrap().path(), ascii_bin.as_path());
        }

        #[tokio::test]
        async fn staged_self_update_promotes_and_gc_respects_leases() {
            let dir = tempfile::tempdir().unwrap();
            let cli_dir = dir.path().join("cli");
            let gen1_dir = cli_dir.join("generations").join("1111");
            let gen1_bin = gen1_dir.join("boat");

            // Self-update replaces itself ($0) with a v1.0.2 script, then on next update v1.0.3.
            let gen1_script = r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  echo "boat 1.0.1"
  exit 0
fi
[ "$1" = "--json" ] && shift
if [ "$1" = "self-update" ]; then
  cat > "$0" <<'EOF'
#!/bin/sh
if [ "$1" = "--version" ]; then echo "boat 1.0.2"; exit 0; fi
[ "$1" = "--json" ] && shift
if [ "$1" = "self-update" ]; then
  cat > "$0" <<'INNER'
#!/bin/sh
if [ "$1" = "--version" ]; then echo "boat 1.0.3"; exit 0; fi
[ "$1" = "--json" ] && shift
if [ "$1" = "self-update" ]; then echo '{"event":"up_to_date"}'; exit 0; fi
INNER
  chmod +x "$0"
  echo '{"event":"updated","version":"1.0.3"}'
  exit 0
fi
EOF
  chmod +x "$0"
  echo '{"event":"updated","version":"1.0.2"}'
  exit 0
fi
"#;
            write_script(&gen1_bin, gen1_script);
            persist_receipt(
                &cli_dir,
                &CliReceipt {
                    active_id: Some("1111".into()),
                    previous_id: None,
                    enrolled: true,
                    last_checked_at_ms: None,
                    consecutive_failures: 0,
                },
            )
            .unwrap();

            let clock = Arc::new(AtomicU64::new(10_000));
            let clock_read = clock.clone();
            let mgr = Manager::new_for_test(
                dir.path(),
                DiscoveryConfig {
                    override_bin: None,
                    ascii_bin: None,
                    path_bin: None,
                    download_base_url: "http://127.0.0.1:9".to_owned(),
                    platform: None,
                },
                Arc::new(move || clock_read.load(AtomicOrdering::SeqCst)),
                Arc::new(|| {}),
            );
            mgr.probe_initial_version().await;
            assert_eq!(mgr.status().version.as_deref(), Some("1.0.1"));

            let gen1_lease = mgr.acquire_lease().unwrap();
            assert_eq!(gen1_lease.path(), gen1_bin.as_path());

            let out1 = mgr.update_now().await.unwrap();
            assert_eq!(
                out1,
                UpdateOutcome::Updated {
                    version: Some("1.0.2".into()),
                    previous_version: Some("1.0.1".into()),
                }
            );
            assert_eq!(probe_version(&gen1_bin).await.unwrap(), "1.0.1");

            clock.store(20_000, AtomicOrdering::SeqCst);
            let out2 = mgr.update_now().await.unwrap();
            assert_eq!(
                out2,
                UpdateOutcome::Updated {
                    version: Some("1.0.3".into()),
                    previous_version: Some("1.0.2".into()),
                }
            );
            assert!(gen1_dir.exists());

            drop(gen1_lease);
            mgr.collect_retired();
            assert!(!gen1_dir.exists(), "retired generation should be removed once lease drops");

            let out3 = mgr.update_now().await.unwrap();
            assert_eq!(out3, UpdateOutcome::UpToDate { version: Some("1.0.3".into()) });
        }

        #[tokio::test]
        async fn external_migration_respects_newer_version_without_downgrade() {
            let dir = tempfile::tempdir().unwrap();
            let ext_bin = dir.path().join("ext-boat");
            write_script(&ext_bin, &make_version_script("1.2.0", ""));

            let prod_script = make_version_script("1.1.0", "echo '{\"event\":\"up_to_date\"}'");
            let hits = Arc::new(AtomicUsize::new(0));
            let base =
                spawn_download_server(prod_script.into_bytes(), None, hits.clone(), Duration::ZERO)
                    .await;

            let mgr = Manager::new_for_test(
                dir.path(),
                DiscoveryConfig {
                    override_bin: None,
                    ascii_bin: Some(ext_bin.clone()),
                    path_bin: None,
                    download_base_url: base,
                    platform: None,
                },
                Arc::new(|| 5000),
                Arc::new(|| {}),
            );
            let out = mgr.update_now().await.unwrap();
            assert_eq!(out, UpdateOutcome::UpToDate { version: Some("1.2.0".into()) });
            assert_eq!(mgr.status().management, BoatCliManagement::External);
            assert_eq!(mgr.acquire_lease().unwrap().path(), ext_bin.as_path());
        }

        #[tokio::test]
        async fn unsupported_self_update_falls_back_to_verified_download_and_rejects_bad_sha() {
            let dir = tempfile::tempdir().unwrap();
            let cli_dir = dir.path().join("cli");
            let gen1_bin = cli_dir.join("generations").join("aaaa").join("boat");
            write_script(
                &gen1_bin,
                &make_version_script("1.0.0", "echo 'unrecognized subcommand self-update' >&2; exit 2"),
            );
            persist_receipt(
                &cli_dir,
                &CliReceipt {
                    active_id: Some("aaaa".into()),
                    previous_id: None,
                    enrolled: true,
                    last_checked_at_ms: None,
                    consecutive_failures: 0,
                },
            )
            .unwrap();

            let prod_script = make_version_script("1.0.5", "echo '{\"event\":\"up_to_date\"}'");
            let bad_base = spawn_download_server(
                prod_script.clone().into_bytes(),
                Some("0".repeat(64)),
                Arc::new(AtomicUsize::new(0)),
                Duration::ZERO,
            )
            .await;

            let mgr_bad = Manager::new_for_test(
                dir.path(),
                DiscoveryConfig {
                    override_bin: None,
                    ascii_bin: None,
                    path_bin: None,
                    download_base_url: bad_base,
                    platform: None,
                },
                Arc::new(|| 1000),
                Arc::new(|| {}),
            );
            let err = mgr_bad.update_now().await.unwrap_err();
            assert_eq!(
                err,
                UpdateError::Failed("Downloaded Boat CLI failed integrity verification.".into())
            );
            assert_eq!(mgr_bad.acquire_lease().unwrap().path(), gen1_bin.as_path());

            let good_base = spawn_download_server(
                prod_script.into_bytes(),
                None,
                Arc::new(AtomicUsize::new(0)),
                Duration::ZERO,
            )
            .await;
            let mgr_good = Manager::new_for_test(
                dir.path(),
                DiscoveryConfig {
                    override_bin: None,
                    ascii_bin: None,
                    path_bin: None,
                    download_base_url: good_base,
                    platform: None,
                },
                Arc::new(|| 2000),
                Arc::new(|| {}),
            );
            mgr_good.probe_initial_version().await;
            let out = mgr_good.update_now().await.unwrap();
            assert_eq!(
                out,
                UpdateOutcome::Updated {
                    version: Some("1.0.5".into()),
                    previous_version: Some("1.0.0".into()),
                }
            );
            assert_eq!(mgr_good.status().version.as_deref(), Some("1.0.5"));
        }

        #[tokio::test]
        async fn concurrent_updates_coalesce_into_single_download() {
            let dir = tempfile::tempdir().unwrap();
            let ext_bin = dir.path().join("ext-boat");
            write_script(&ext_bin, &make_version_script("1.0.0", ""));

            let prod_script = make_version_script("1.0.10", "echo '{\"event\":\"up_to_date\"}'");
            let hits = Arc::new(AtomicUsize::new(0));
            let base = spawn_download_server(
                prod_script.into_bytes(),
                None,
                hits.clone(),
                Duration::from_millis(80),
            )
            .await;

            let mgr = Manager::new_for_test(
                dir.path(),
                DiscoveryConfig {
                    override_bin: None,
                    ascii_bin: Some(ext_bin),
                    path_bin: None,
                    download_base_url: base,
                    platform: None,
                },
                Arc::new(|| 3000),
                Arc::new(|| {}),
            );

            let (r1, r2) = tokio::join!(mgr.update_now(), mgr.update_now());
            assert_eq!(r1.unwrap(), r2.unwrap());
            assert_eq!(hits.load(AtomicOrdering::SeqCst), 1);
            assert_eq!(mgr.status().management, BoatCliManagement::Managed);
            assert_eq!(mgr.status().version.as_deref(), Some("1.0.10"));
        }

        #[tokio::test]
        async fn aborting_in_flight_update_resets_status_from_updating() {
            let dir = tempfile::tempdir().unwrap();
            let ext_bin = dir.path().join("ext-boat");
            write_script(&ext_bin, &make_version_script("1.0.0", ""));

            let prod_script = make_version_script("1.0.10", "echo '{\"event\":\"up_to_date\"}'");
            let base = spawn_download_server(
                prod_script.into_bytes(),
                None,
                Arc::new(AtomicUsize::new(0)),
                Duration::from_secs(5),
            )
            .await;

            let mgr = Manager::new_for_test(
                dir.path(),
                DiscoveryConfig {
                    override_bin: None,
                    ascii_bin: Some(ext_bin),
                    path_bin: None,
                    download_base_url: base,
                    platform: None,
                },
                Arc::new(|| 3000),
                Arc::new(|| {}),
            );

            let mgr_bg = mgr.clone();
            let task = tokio::spawn(async move {
                let _ = mgr_bg.update_now().await;
            });
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert_eq!(mgr.status().update, BoatCliUpdateState::Updating);

            task.abort();
            let _ = task.await;
            assert_eq!(mgr.status().update, BoatCliUpdateState::Idle);
        }
    }
}
