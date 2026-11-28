use super::release::{SPAWN_BUSY_RETRY_CAP, is_spawn_busy};
use anyhow::{Context, Result, bail};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub(super) const EXE_NAME: &str = if cfg!(windows) { "boat.exe" } else { "boat" };
pub(super) const DEFAULT_DOWNLOAD_BASE_URL: &str = "https://boat.dev";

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
#[serde(
    tag = "status",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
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
    #[serde(rename = "autoUpdate")]
    pub auto_update: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(
    tag = "outcome",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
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

#[derive(Debug)]
pub(super) struct Generation {
    pub(super) id: String,
    pub(super) dir: PathBuf,
    pub(super) bin: PathBuf,
    pub(super) version: Mutex<Option<String>>,
}

impl Generation {
    pub(super) fn version(&self) -> Option<String> {
        self.version.lock().unwrap().clone()
    }

    pub(super) fn set_version_if_empty(&self, version: String) -> bool {
        let mut slot = self.version.lock().unwrap();
        if slot.is_none() {
            *slot = Some(version);
            true
        } else {
            false
        }
    }

    pub(super) fn set_version(&self, version: String) -> bool {
        let mut slot = self.version.lock().unwrap();
        if slot.as_deref() != Some(version.as_str()) {
            *slot = Some(version);
            true
        } else {
            false
        }
    }
}

#[derive(Clone, Debug)]
pub(super) enum Selection {
    Override {
        path: PathBuf,
        version: Option<String>,
    },
    InvalidOverride,
    Managed(Arc<Generation>),
    External {
        path: PathBuf,
        version: Option<String>,
    },
    Missing,
}

impl Selection {
    pub(super) fn management(&self) -> BoatCliManagement {
        match self {
            Self::Missing => BoatCliManagement::Missing,
            Self::InvalidOverride => BoatCliManagement::InvalidOverride,
            Self::Override { .. } => BoatCliManagement::Override,
            Self::External { .. } => BoatCliManagement::External,
            Self::Managed(_) => BoatCliManagement::Managed,
        }
    }

    pub(super) fn version(&self) -> Option<String> {
        match self {
            Self::Override { version, .. } | Self::External { version, .. } => version.clone(),
            Self::Managed(generation) => generation.version(),
            Self::InvalidOverride | Self::Missing => None,
        }
    }

    pub(super) fn is_available(&self) -> bool {
        matches!(
            self,
            Self::Override { .. } | Self::External { .. } | Self::Managed(_)
        )
    }

    pub(super) fn lease(&self) -> Result<ExecutableLease> {
        match self {
            Self::Override { path, .. } | Self::External { path, .. } => {
                Ok(ExecutableLease::Path(path.clone()))
            }
            Self::Managed(generation) => {
                generation.validate()?;
                Ok(ExecutableLease::Managed(generation.clone()))
            }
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
    _child: tokio::process::Child,
    _lease: ExecutableLease,
}

impl BoatForward {
    pub(super) fn new(child: tokio::process::Child, lease: ExecutableLease) -> Self {
        Self {
            _child: child,
            _lease: lease,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) struct Receipt {
    pub(super) active_id: Option<String>,
    pub(super) previous_id: Option<String>,
    pub(super) enrolled: bool,
    pub(super) last_checked_at_ms: Option<u64>,
    pub(super) consecutive_failures: u32,
}

#[derive(Clone, Debug)]
pub(super) struct DiscoveryConfig {
    pub(super) override_bin: Option<OsString>,
    pub(super) ascii_bin: Option<PathBuf>,
    pub(super) path_bin: Option<PathBuf>,
    pub(super) download_base_url: String,
}

impl DiscoveryConfig {
    pub(super) fn from_env() -> Self {
        let override_bin = std::env::var_os("SAIL_BOAT_BIN").filter(|v| !v.is_empty());
        let ascii_bin = dirs::home_dir().map(|h| h.join(".ascii").join("bin").join(EXE_NAME));
        let path_bin = which::which("boat").ok();
        Self {
            override_bin,
            ascii_bin,
            path_bin,
            download_base_url: DEFAULT_DOWNLOAD_BASE_URL.to_owned(),
        }
    }
}

pub(super) fn resolve_initial(
    cli_dir: Option<&Path>,
    receipt: &Receipt,
    discovery: &DiscoveryConfig,
) -> (Selection, Option<Arc<Generation>>) {
    if discovery.override_bin.is_some() {
        return (resolve_external(discovery), None);
    }

    if let Some(cli_dir) = cli_dir {
        let active = receipt
            .active_id
            .as_deref()
            .and_then(|id| load_generation(cli_dir, id));
        let previous = receipt
            .previous_id
            .as_deref()
            .filter(|id| {
                !receipt
                    .active_id
                    .as_deref()
                    .is_some_and(|active| active.eq_ignore_ascii_case(id))
            })
            .and_then(|id| load_generation(cli_dir, id));

        if let Some(active_gen) = active {
            return (Selection::Managed(active_gen), previous);
        }
        if let Some(prev_gen) = previous {
            return (Selection::Managed(prev_gen), None);
        }
    }

    (resolve_external(discovery), None)
}

pub(super) fn resolve_external(discovery: &DiscoveryConfig) -> Selection {
    if let Some(raw_override) = &discovery.override_bin {
        return match which::which(raw_override) {
            Ok(path) => Selection::Override {
                path,
                version: None,
            },
            Err(_) => Selection::InvalidOverride,
        };
    }
    discovery
        .ascii_bin
        .iter()
        .chain(&discovery.path_bin)
        .find(|path| is_executable_file(path))
        .map_or(Selection::Missing, |path| Selection::External {
            path: path.clone(),
            version: None,
        })
}

pub(super) fn load_generation(cli_dir: &Path, id: &str) -> Option<Arc<Generation>> {
    if !is_valid_generation_id(id) {
        return None;
    }
    let dir = generation_dir(cli_dir, id).ok()?;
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

pub(super) fn persist_receipt(cli_dir: &Path, receipt: &Receipt) -> Result<()> {
    if let Some(parent) = cli_dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    ensure_directory(cli_dir, true).with_context(|| format!("creating {}", cli_dir.display()))?;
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

pub(super) fn is_valid_generation_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn generate_generation_id() -> String {
    let mut bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn ensure_regular_file(path: &Path) -> Result<()> {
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
    std::fs::symlink_metadata(path).is_ok_and(is_executable_metadata)
}

fn is_executable_file(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(is_executable_metadata)
}

fn is_executable_metadata(meta: std::fs::Metadata) -> bool {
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

pub(super) fn set_executable(path: &Path) -> Result<()> {
    ensure_regular_file(path)?;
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

pub(super) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl Generation {
    pub(super) fn validate(&self) -> Result<()> {
        let cli_dir = self
            .dir
            .parent()
            .and_then(Path::parent)
            .context("invalid generation path")?;
        generation_dir(cli_dir, &self.id)?;
        anyhow::ensure!(
            is_regular_executable(&self.bin),
            "invalid managed Boat CLI executable"
        );
        Ok(())
    }
}

pub(super) enum ReceiptLoad {
    Loaded(Receipt),
    Missing,
    Corrupt,
}

pub(super) fn load_receipt(cli_dir: &Path) -> ReceiptLoad {
    let path = cli_dir.join("state.json");
    if let Err(e) = ensure_directory(cli_dir, false) {
        return if e
            .downcast_ref::<std::io::Error>()
            .is_some_and(|e| e.kind() == ErrorKind::NotFound)
        {
            ReceiptLoad::Missing
        } else {
            ReceiptLoad::Corrupt
        };
    }
    match std::fs::symlink_metadata(&path) {
        Err(e) if e.kind() == ErrorKind::NotFound => ReceiptLoad::Missing,
        Ok(meta) if meta.file_type().is_file() => match std::fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Receipt>(&raw).ok())
        {
            Some(receipt)
                if receipt
                    .active_id
                    .iter()
                    .chain(&receipt.previous_id)
                    .all(|id| is_valid_generation_id(id)) =>
            {
                ReceiptLoad::Loaded(receipt)
            }
            _ => ReceiptLoad::Corrupt,
        },
        _ => ReceiptLoad::Corrupt,
    }
}

pub(super) fn initialize(cli_dir: &Path) -> ReceiptLoad {
    let loaded = load_receipt(cli_dir);
    cleanup_stale_staging(cli_dir);
    match &loaded {
        ReceiptLoad::Corrupt => {}
        ReceiptLoad::Missing => sweep_orphans(cli_dir, &Receipt::default()),
        ReceiptLoad::Loaded(receipt) => sweep_orphans(cli_dir, receipt),
    }
    loaded
}

fn ensure_directory(path: &Path, create: bool) -> Result<()> {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound && create => match std::fs::create_dir(path) {
            Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e.into()),
            _ => {}
        },
        Err(e) => return Err(e.into()),
        Ok(_) => {}
    }
    anyhow::ensure!(
        std::fs::symlink_metadata(path)?.file_type().is_dir(),
        "expected real directory at {}",
        path.display()
    );
    Ok(())
}

fn managed_directory(cli_dir: &Path, name: &str, create: bool) -> Result<PathBuf> {
    if create && let Some(parent) = cli_dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    ensure_directory(cli_dir, create)?;
    let dir = cli_dir.join(name);
    ensure_directory(&dir, create)?;
    Ok(dir)
}

fn generation_dir(cli_dir: &Path, id: &str) -> Result<PathBuf> {
    anyhow::ensure!(is_valid_generation_id(id), "invalid generation ID");
    let dir = managed_directory(cli_dir, "generations", false)?.join(id);
    ensure_directory(&dir, false)?;
    Ok(dir)
}

pub(super) fn remove_generation(cli_dir: &Path, id: &str) -> Result<()> {
    let result = generation_dir(cli_dir, id).and_then(|dir| Ok(std::fs::remove_dir_all(dir)?));
    match result {
        Err(e)
            if e.downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == ErrorKind::NotFound) =>
        {
            Ok(())
        }
        other => other,
    }
}

pub(super) fn collect_retired(cli_dir: &Path, retired: &mut Vec<Arc<Generation>>) {
    retired.retain(|generation| {
        Arc::strong_count(generation) != 1 || remove_generation(cli_dir, &generation.id).is_err()
    });
}

fn sweep_orphans(cli_dir: &Path, receipt: &Receipt) {
    if let Ok(dir) = managed_directory(cli_dir, "generations", false)
        && let Ok(entries) = std::fs::read_dir(dir)
    {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if let Some(id) = name.to_str()
                && !receipt
                    .active_id
                    .iter()
                    .chain(&receipt.previous_id)
                    .any(|kept| kept.eq_ignore_ascii_case(id))
                && is_valid_generation_id(id)
            {
                let _ = remove_generation(cli_dir, id);
            }
        }
    }
}

fn remove_staging_entry(path: &Path) -> std::io::Result<()> {
    let ty = std::fs::symlink_metadata(path)?.file_type();
    if ty.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        #[cfg(windows)]
        {
            use std::os::windows::fs::FileTypeExt;
            if ty.is_symlink_dir() {
                return std::fs::remove_dir(path);
            }
        }
        std::fs::remove_file(path)
    }
}

fn cleanup_stale_staging(cli_dir: &Path) {
    if let Ok(dir) = managed_directory(cli_dir, "staging", false)
        && let Ok(entries) = std::fs::read_dir(dir)
    {
        for entry in entries.flatten() {
            let _ = remove_staging_entry(&entry.path());
        }
    }
}

pub(super) struct StagingDirGuard {
    cli_dir: PathBuf,
    pub(super) id: String,
}

impl StagingDirGuard {
    pub(super) fn create(cli_dir: &Path) -> Result<Self> {
        let id = generate_generation_id();
        let dir = managed_directory(cli_dir, "staging", true)?.join(&id);
        std::fs::create_dir(&dir)?;
        Ok(Self {
            cli_dir: cli_dir.to_owned(),
            id,
        })
    }

    fn dir(&self) -> Result<PathBuf> {
        let dir = managed_directory(&self.cli_dir, "staging", false)?.join(&self.id);
        ensure_directory(&dir, false)?;
        Ok(dir)
    }

    pub(super) fn bin(&self) -> Result<PathBuf> {
        Ok(self.dir()?.join(EXE_NAME))
    }
}

impl Drop for StagingDirGuard {
    fn drop(&mut self) {
        if let Ok(dir) = self.dir() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

pub(super) async fn promote_generation(
    staging: &StagingDirGuard,
    version: String,
) -> Result<Arc<Generation>> {
    let cli_dir = &staging.cli_dir;
    let staged_bin = staging.bin()?;
    ensure_regular_file(&staged_bin)?;
    let id = staging.id.clone();
    let dir = managed_directory(cli_dir, "generations", true)?.join(&id);
    std::fs::create_dir(&dir)?;
    let bin = dir.join(EXE_NAME);
    let mut guard = PromotionGuard {
        cli_dir,
        id: &id,
        committed: false,
    };
    let deadline = tokio::time::Instant::now() + SPAWN_BUSY_RETRY_CAP;
    loop {
        generation_dir(cli_dir, &id)?;
        let staged_bin = staging.bin()?;
        ensure_regular_file(&staged_bin)?;
        match std::fs::rename(staged_bin, &bin) {
            Ok(()) => break,
            Err(e) if is_spawn_busy(&e) && tokio::time::Instant::now() < deadline => {
                tokio::time::sleep_until(
                    (tokio::time::Instant::now() + Duration::from_millis(20)).min(deadline),
                )
                .await;
            }
            Err(e) => return Err(e).context("promoting staged Boat CLI"),
        }
    }
    guard.committed = true;
    Ok(Arc::new(Generation {
        id: id.clone(),
        dir,
        bin,
        version: Mutex::new(Some(version)),
    }))
}

struct PromotionGuard<'a> {
    cli_dir: &'a Path,
    id: &'a str,
    committed: bool,
}

impl Drop for PromotionGuard<'_> {
    fn drop(&mut self) {
        if !self.committed {
            let _ = remove_generation(self.cli_dir, self.id);
        }
    }
}
