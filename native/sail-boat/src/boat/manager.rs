#[cfg(test)]
use super::store::DEFAULT_DOWNLOAD_BASE_URL;
pub use super::store::{
    BoatCliManagement, BoatCliStatus, BoatCliUpdateState, UpdateError, UpdateOutcome,
};
use super::{
    release::{
        SELF_UPDATE_TIMEOUT, SelfUpdateOutcome, compare_semver, parse_self_update, probe_version,
        run_boat_raw, sanitize_error, verified_download,
    },
    store::{
        DiscoveryConfig, ExecutableLease, Generation, Receipt, ReceiptLoad, Selection,
        StagingDirGuard, collect_retired, initialize, now_ms, persist_receipt, promote_generation,
        remove_generation, resolve_external, resolve_initial, set_executable,
    },
};
use anyhow::{Context, Result, anyhow, bail};
use std::{
    cmp::Ordering,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{Notify, watch};

const SETTLE_DELAY: Duration = Duration::from_secs(5);
const BACKOFF_STEPS_SECS: [u64; 3] = [5 * 60, 15 * 60, 60 * 60];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UpdateTrigger {
    Install,
    Manual,
    Background,
}

enum ProbeTarget {
    Managed(Arc<Generation>),
    Path(PathBuf),
}

type InFlightResult = std::result::Result<UpdateOutcome, UpdateError>;
type ClockFn = Arc<dyn Fn() -> u64 + Send + Sync>;

struct ManagerState {
    selection: Selection,
    previous_gen: Option<Arc<Generation>>,
    retired: Vec<Arc<Generation>>,
    // Probe failures do not authorize GC; a durable promotion does.
    deferred_retirement: Vec<Arc<Generation>>,
    discovery_epoch: u64,
    receipt: Receipt,
    receipt_corrupt: bool,
    failures: u32,
    update: BoatCliUpdateState,
    in_flight: Option<watch::Receiver<Option<InFlightResult>>>,
    shutting_down: bool,
}

pub(super) struct Manager {
    cli_dir: Option<PathBuf>,
    discovery: DiscoveryConfig,
    clock: ClockFn,
    on_change: Arc<dyn Fn() + Send + Sync>,
    shutdown_tx: watch::Sender<bool>,
    refresh_from_env: bool,
    auto_update: bool,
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
            true,
            automatic_updates_enabled(std::env::var("BOAT_NO_UPDATE").ok().as_deref()),
        )
    }

    #[cfg(test)]
    pub(super) fn fixed(bin: PathBuf) -> Arc<Self> {
        let manager = Self::new_inner(
            None,
            DiscoveryConfig {
                override_bin: None,
                ascii_bin: None,
                path_bin: None,
                download_base_url: DEFAULT_DOWNLOAD_BASE_URL.to_owned(),
            },
            Arc::new(now_ms),
            Arc::new(|| {}),
            false,
            false,
        );
        manager.state.lock().unwrap().selection = Selection::Override {
            path: bin,
            version: None,
        };
        manager
    }

    #[cfg(test)]
    pub(super) fn new_for_test(
        data_dir: &Path,
        discovery: DiscoveryConfig,
        clock: ClockFn,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Arc<Self> {
        Self::new_inner(
            Some(data_dir.join("cli")),
            discovery,
            clock,
            on_change,
            false,
            true,
        )
    }

    fn new_inner(
        cli_dir: Option<PathBuf>,
        discovery: DiscoveryConfig,
        clock: ClockFn,
        on_change: Arc<dyn Fn() + Send + Sync>,
        refresh_from_env: bool,
        auto_update: bool,
    ) -> Arc<Self> {
        let loaded = cli_dir
            .as_deref()
            .map(initialize)
            .unwrap_or(ReceiptLoad::Missing);
        let receipt_corrupt = matches!(loaded, ReceiptLoad::Corrupt);
        let receipt = match loaded {
            ReceiptLoad::Loaded(receipt) => receipt,
            _ => Receipt::default(),
        };
        let failures = receipt.consecutive_failures;

        let (selection, previous_gen) = resolve_initial(cli_dir.as_deref(), &receipt, &discovery);

        Arc::new(Self {
            cli_dir,
            discovery,
            clock,
            on_change,
            shutdown_tx: watch::channel(false).0,
            refresh_from_env,
            auto_update,
            wake_maintenance: Notify::new(),
            state: Mutex::new(ManagerState {
                selection,
                previous_gen,
                retired: Vec::new(),
                deferred_retirement: Vec::new(),
                discovery_epoch: 0,
                receipt,
                receipt_corrupt,
                failures,
                update: BoatCliUpdateState::Idle,
                in_flight: None,
                shutting_down: false,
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
            auto_update: self.auto_update
                && !matches!(
                    st.selection,
                    Selection::Override { .. } | Selection::InvalidOverride
                ),
        }
    }

    pub(super) fn acquire_lease(&self) -> Result<ExecutableLease> {
        self.state.lock().unwrap().selection.lease()
    }

    pub(super) async fn probe_initial_version(&self) {
        let (target, epoch) = {
            let mut st = self.state.lock().unwrap();
            if st.selection.version().is_some() || st.in_flight.is_some() || st.shutting_down {
                return;
            }
            st.discovery_epoch += 1;
            let target = match &st.selection {
                Selection::Managed(generation) => Some(ProbeTarget::Managed(generation.clone())),
                Selection::Override { path, .. } | Selection::External { path, .. } => {
                    Some(ProbeTarget::Path(path.clone()))
                }
                Selection::InvalidOverride | Selection::Missing => None,
            };
            (target, st.discovery_epoch)
        };
        let Some(target) = target else { return };
        match target {
            ProbeTarget::Managed(generation) => {
                if generation.validate().is_ok()
                    && let Ok(version) = probe_version(&generation.bin).await
                {
                    let changed = {
                        let st = self.state.lock().unwrap();
                        st.discovery_epoch == epoch
                            && matches!(
                                &st.selection,
                                Selection::Managed(current) if Arc::ptr_eq(current, &generation)
                            )
                            && generation.set_version_if_empty(version)
                    };
                    if changed {
                        self.notify_change();
                    }
                } else {
                    let _ = self.recover_damaged_managed(generation, epoch).await;
                }
            }
            ProbeTarget::Path(path) => {
                let Ok(version) = probe_version(&path).await else {
                    return;
                };
                let changed = {
                    let mut st = self.state.lock().unwrap();
                    if st.discovery_epoch != epoch {
                        return;
                    }
                    match &mut st.selection {
                        Selection::Override {
                            path: current,
                            version: slot,
                        }
                        | Selection::External {
                            path: current,
                            version: slot,
                        } if current == &path && slot.is_none() => {
                            *slot = Some(version);
                            true
                        }
                        _ => false,
                    }
                };
                if changed {
                    self.notify_change();
                }
            }
        }
    }

    async fn resolve_and_probe_external(&self) -> Selection {
        let discovery = if self.refresh_from_env {
            DiscoveryConfig::from_env()
        } else {
            self.discovery.clone()
        };
        let mut next = resolve_external(&discovery);
        if let Selection::External { path, version } | Selection::Override { path, version } =
            &mut next
        {
            *version = probe_version(path).await.ok();
        }
        next
    }

    async fn recover_damaged_managed(
        &self,
        broken: Arc<Generation>,
        epoch: u64,
    ) -> Result<Option<u64>> {
        let prev = {
            let st = self.state.lock().unwrap();
            if st.discovery_epoch != epoch || st.in_flight.is_some() || st.shutting_down {
                return Ok(None);
            }
            match &st.selection {
                Selection::Managed(current) if Arc::ptr_eq(current, &broken) => {
                    st.previous_gen.clone()
                }
                _ => return Ok(None),
            }
        };
        let committed_epoch = if let Some(prev_gen) = &prev
            && prev_gen.validate().is_ok()
            && let Ok(prev_version) = probe_version(&prev_gen.bin).await
        {
            let mut st = self.state.lock().unwrap();
            if st.discovery_epoch != epoch
                || st.in_flight.is_some()
                || st.shutting_down
                || !matches!(&st.selection, Selection::Managed(current) if Arc::ptr_eq(current, &broken))
                || !st
                    .previous_gen
                    .as_ref()
                    .is_some_and(|p| Arc::ptr_eq(p, prev_gen))
            {
                return Ok(None);
            }
            let cli_dir = self
                .cli_dir
                .as_deref()
                .filter(|_| !st.receipt_corrupt)
                .context("Boat CLI rollback receipt is unavailable")?;
            let mut next_receipt = st.receipt.clone();
            next_receipt.active_id = Some(prev_gen.id.clone());
            next_receipt.previous_id = None;
            if let Err(e) = persist_receipt(cli_dir, &next_receipt) {
                tracing::warn!("persisting Boat CLI receipt after rollback: {e:#}");
                return Err(e);
            }
            prev_gen.set_version(prev_version);
            st.receipt = next_receipt;
            st.selection = Selection::Managed(prev_gen.clone());
            st.previous_gen = None;
            st.discovery_epoch += 1;
            st.deferred_retirement.push(broken);
            st.discovery_epoch
        } else {
            let next = self.resolve_and_probe_external().await;
            let mut st = self.state.lock().unwrap();
            if st.discovery_epoch != epoch
                || st.in_flight.is_some()
                || st.shutting_down
                || !matches!(&st.selection, Selection::Managed(current) if Arc::ptr_eq(current, &broken))
            {
                return Ok(None);
            }
            st.selection = next;
            st.discovery_epoch += 1;
            st.deferred_retirement.push(broken);
            st.discovery_epoch
        };
        self.notify_change();
        self.wake_maintenance.notify_one();
        Ok(Some(committed_epoch))
    }

    pub(super) async fn ensure_available(&self) -> Result<()> {
        self.run_single_flight(UpdateTrigger::Install)
            .await
            .map(|_| ())
            .map_err(|e| anyhow!("{e}"))
    }

    pub(super) async fn update_now(&self) -> std::result::Result<UpdateOutcome, UpdateError> {
        self.run_single_flight(UpdateTrigger::Manual).await
    }

    pub(super) async fn run_maintenance(
        &self,
        interval: Option<Duration>,
        mut shutdown: watch::Receiver<bool>,
    ) {
        self.probe_initial_version().await;
        let Some(interval) = interval.filter(|_| self.auto_update) else {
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
            let next_delay = match self.maintenance_decision(interval) {
                MaintenanceDecision::Skip => interval,
                MaintenanceDecision::Wait(delay) => delay,
                MaintenanceDecision::RunNow => {
                    match self.run_single_flight(UpdateTrigger::Background).await {
                        Ok(_) | Err(UpdateError::Refused(_)) => interval,
                        Err(UpdateError::Failed(_)) => {
                            let failures = self.state.lock().unwrap().failures;
                            backoff_with_jitter(failures)
                        }
                    }
                }
            };
            if sleep_or_shutdown(next_delay, &mut shutdown, Some(&self.wake_maintenance)).await {
                return;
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

    pub(super) async fn refresh_discovery(&self) {
        let _ = self.refresh_discovery_epoch().await;
    }

    async fn refresh_discovery_epoch(&self) -> Result<Option<u64>> {
        let (managed, epoch) = {
            let mut st = self.state.lock().unwrap();
            if st.in_flight.is_some() || st.shutting_down {
                return Ok(None);
            }
            if self.cli_dir.is_none() {
                return Ok(Some(st.discovery_epoch));
            }
            st.discovery_epoch += 1;
            let managed = match &st.selection {
                Selection::Managed(generation) => Some(generation.clone()),
                _ => None,
            };
            (managed, st.discovery_epoch)
        };
        if let Some(generation) = managed {
            if generation.validate().is_ok()
                && let Ok(version) = probe_version(&generation.bin).await
            {
                let changed = {
                    let st = self.state.lock().unwrap();
                    if st.discovery_epoch != epoch || st.shutting_down {
                        return Ok(None);
                    }
                    matches!(
                        &st.selection,
                        Selection::Managed(current) if Arc::ptr_eq(current, &generation)
                    ) && generation.set_version(version)
                };
                if changed {
                    self.notify_change();
                }
                return Ok(Some(epoch));
            }
            return self.recover_damaged_managed(generation, epoch).await;
        }

        let next = self.resolve_and_probe_external().await;
        let (selection_changed, version_changed, committed_epoch) = {
            let mut st = self.state.lock().unwrap();
            if st.discovery_epoch != epoch
                || st.in_flight.is_some()
                || st.shutting_down
                || matches!(st.selection, Selection::Managed(_))
            {
                return Ok(None);
            }
            let same_target = match (&st.selection, &next) {
                (Selection::External { path: a, .. }, Selection::External { path: b, .. })
                | (Selection::Override { path: a, .. }, Selection::Override { path: b, .. }) => {
                    a == b
                }
                (Selection::Missing, Selection::Missing)
                | (Selection::InvalidOverride, Selection::InvalidOverride) => true,
                _ => false,
            };
            if !same_target {
                st.selection = next;
                st.discovery_epoch += 1;
                (true, false, st.discovery_epoch)
            } else {
                let next_version = next.version();
                let updated = match &mut st.selection {
                    Selection::External { version: slot, .. }
                    | Selection::Override { version: slot, .. }
                        if *slot != next_version =>
                    {
                        *slot = next_version;
                        true
                    }
                    _ => false,
                };
                (false, updated, st.discovery_epoch)
            }
        };
        if selection_changed {
            self.notify_change();
            self.wake_maintenance.notify_one();
        } else if version_changed {
            self.notify_change();
        }
        Ok(Some(committed_epoch))
    }

    pub(super) async fn shutdown(&self) {
        let mut in_flight = {
            let mut st = self.state.lock().unwrap();
            st.shutting_down = true;
            self.shutdown_tx.send_replace(true);
            st.in_flight.clone()
        };
        if let Some(rx) = &mut in_flight {
            let _ = rx.wait_for(Option::is_some).await;
        }
    }

    async fn run_single_flight(&self, trigger: UpdateTrigger) -> InFlightResult {
        loop {
            let setup_epoch = if trigger == UpdateTrigger::Install {
                let in_flight = self.state.lock().unwrap().in_flight.clone();
                if let Some(mut rx) = in_flight {
                    let _ = rx.wait_for(Option::is_some).await;
                    continue;
                }
                self.refresh_discovery_epoch()
                    .await
                    .map_err(|e| UpdateError::Failed(sanitize_error(&e)))?
            } else {
                None
            };
            let admission = {
                let mut st = self.state.lock().unwrap();
                if st.shutting_down {
                    return Err(UpdateError::Refused(
                        "Boat daemon is shutting down.".to_owned(),
                    ));
                }
                if let Some(rx) = &st.in_flight {
                    Admission::Wait(rx.clone())
                } else if trigger == UpdateTrigger::Install
                    && setup_epoch != Some(st.discovery_epoch)
                {
                    continue;
                } else {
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
                                "SAIL_BOAT_BIN does not point to an executable Boat CLI."
                                    .to_owned(),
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
                    let prior_update = st.update.clone();
                    let (tx, rx) = watch::channel(None);
                    st.discovery_epoch += 1;
                    st.in_flight = Some(rx);
                    st.update = BoatCliUpdateState::Updating;
                    Admission::Lead(
                        st.selection.clone(),
                        TransactionGuard {
                            manager: self,
                            tx: Some(tx),
                            prior_update,
                        },
                    )
                }
            };
            let (selection, guard) = match admission {
                Admission::Wait(mut rx) => {
                    if let Ok(result) = rx.wait_for(Option::is_some).await
                        && trigger != UpdateTrigger::Install
                    {
                        return result.clone().unwrap();
                    }
                    continue;
                }
                Admission::Lead(selection, guard) => (selection, guard),
            };
            self.notify_change();

            let result = self.execute_update(selection).await;
            let (outcome, next_update) = match result {
                Ok(outcome) => {
                    let next = match &outcome {
                        UpdateOutcome::UpToDate { .. } => BoatCliUpdateState::UpToDate,
                        UpdateOutcome::Updated {
                            previous_version, ..
                        } => BoatCliUpdateState::Updated {
                            previous_version: previous_version.clone(),
                        },
                    };
                    (Ok(outcome), next)
                }
                Err(_) if *self.shutdown_tx.borrow() => {
                    return Err(UpdateError::Refused(
                        "Boat daemon is shutting down.".to_owned(),
                    ));
                }
                Err(raw_err) => {
                    tracing::warn!("Boat CLI update failed: {raw_err:#}");
                    let message = sanitize_error(&raw_err);
                    self.record_failure();
                    (
                        Err(UpdateError::Failed(message.clone())),
                        BoatCliUpdateState::Failed { message },
                    )
                }
            };
            self.collect_retired();
            if trigger != UpdateTrigger::Background && outcome.is_ok() {
                self.wake_maintenance.notify_one();
            }
            guard.complete(outcome.clone(), next_update);
            return outcome;
        }
    }

    async fn execute_update(&self, selection: Selection) -> Result<UpdateOutcome> {
        let mut shutdown = self.shutdown_tx.subscribe();
        tokio::select! {
            biased;
            _ = shutdown.wait_for(|stop| *stop) => bail!("Boat daemon is shutting down"),
            result = self.update_selection(selection) => result,
        }
    }

    async fn update_selection(&self, selection: Selection) -> Result<UpdateOutcome> {
        let cli_dir = self
            .cli_dir
            .as_deref()
            .context("Boat CLI directory is not configured")?;
        if let Selection::Managed(current_gen) = &selection
            && let Some(outcome) = self.try_self_update_managed(cli_dir, current_gen).await?
        {
            return Ok(outcome);
        }
        self.download_and_promote(cli_dir, &selection).await
    }

    async fn try_self_update_managed(
        &self,
        cli_dir: &Path,
        current_gen: &Arc<Generation>,
    ) -> Result<Option<UpdateOutcome>> {
        if current_gen.validate().is_err() {
            return Ok(None);
        }
        let Ok(previous_version) = probe_version(&current_gen.bin).await else {
            return Ok(None);
        };
        if current_gen.validate().is_err() {
            return Ok(None);
        }
        let staging = StagingDirGuard::create(cli_dir)?;
        let staged_bin = staging.bin()?;
        if let Err(e) = std::fs::copy(&current_gen.bin, &staged_bin) {
            if e.kind() == std::io::ErrorKind::NotFound {
                return Ok(None);
            }
            return Err(e).context("copying managed Boat CLI to staging");
        }
        set_executable(&staged_bin)?;
        let (ok, stdout, stderr) = match run_boat_raw(
            &staged_bin,
            &["--json", "self-update"],
            SELF_UPDATE_TIMEOUT,
        )
        .await
        {
            Ok(output) => output,
            Err(e) if e.downcast_ref::<std::io::Error>().is_some() => return Ok(None),
            Err(e) => return Err(e),
        };
        match parse_self_update(ok, &stdout, &stderr)? {
            SelfUpdateOutcome::Unsupported => Ok(None),
            SelfUpdateOutcome::UpToDate => self
                .commit_up_to_date(cli_dir, Some(previous_version))
                .map(Some),
            SelfUpdateOutcome::Updated => {
                set_executable(&staging.bin()?)?;
                let probed_version = probe_version(&staged_bin)
                    .await
                    .context("verifying updated Boat CLI")?;
                if compare_semver(&previous_version, &probed_version) != Some(Ordering::Less) {
                    return self
                        .commit_up_to_date(cli_dir, Some(previous_version))
                        .map(Some);
                }
                let new_gen = promote_generation(&staging, probed_version).await?;
                self.commit_promoted_generation(cli_dir, new_gen, Some(previous_version), true)
                    .map(Some)
            }
        }
    }

    async fn download_and_promote(
        &self,
        cli_dir: &Path,
        prior_selection: &Selection,
    ) -> Result<UpdateOutcome> {
        let bytes = verified_download(&self.discovery.download_base_url).await?;
        let staging = StagingDirGuard::create(cli_dir)?;
        let staged_bin = staging.bin()?;
        std::fs::write(&staged_bin, &bytes).context("writing staged Boat CLI")?;
        set_executable(&staged_bin)?;
        let probed_version = probe_version(&staged_bin)
            .await
            .context("verifying downloaded Boat CLI")?;

        let previous_version = match prior_selection {
            Selection::External { path, .. } => probe_version(path).await.ok(),
            Selection::Managed(generation) if generation.validate().is_ok() => {
                probe_version(&generation.bin).await.ok()
            }
            _ => None,
        };
        if let Some(previous) = &previous_version {
            let ordering = compare_semver(previous, &probed_version);
            if ordering == Some(Ordering::Greater)
                || (matches!(prior_selection, Selection::Managed(_))
                    && ordering == Some(Ordering::Equal))
            {
                return self.commit_up_to_date(cli_dir, previous_version);
            }
        }
        let prior_managed_healthy =
            matches!(prior_selection, Selection::Managed(_)) && previous_version.is_some();
        let new_gen = promote_generation(&staging, probed_version).await?;
        self.commit_promoted_generation(cli_dir, new_gen, previous_version, prior_managed_healthy)
    }

    fn commit_up_to_date(&self, cli_dir: &Path, version: Option<String>) -> Result<UpdateOutcome> {
        let mut st = self.state.lock().unwrap();
        let mut next_receipt = st.receipt.clone();
        if let Selection::Managed(current) = &st.selection {
            next_receipt.active_id = Some(current.id.clone());
            next_receipt.previous_id = st.previous_gen.as_ref().map(|g| g.id.clone());
        } else if matches!(st.selection, Selection::External { .. })
            && st.deferred_retirement.is_empty()
        {
            next_receipt.active_id = None;
            next_receipt.previous_id = None;
        }
        next_receipt.last_checked_at_ms = Some((self.clock)());
        next_receipt.consecutive_failures = 0;
        persist_receipt(cli_dir, &next_receipt)?;
        st.discovery_epoch += 1;
        st.receipt = next_receipt;
        st.receipt_corrupt = false;
        st.failures = 0;
        if matches!(st.selection, Selection::External { .. })
            && st.deferred_retirement.is_empty()
            && let Some(older) = st.previous_gen.take()
        {
            st.retired.push(older);
        }
        match &mut st.selection {
            Selection::Managed(current) => {
                if let Some(version) = &version {
                    current.set_version(version.clone());
                }
            }
            Selection::External { version: slot, .. } => *slot = version.clone(),
            _ => {}
        }
        Ok(UpdateOutcome::UpToDate { version })
    }

    fn commit_promoted_generation(
        &self,
        cli_dir: &Path,
        new_gen: Arc<Generation>,
        previous_version: Option<String>,
        prior_managed_healthy: bool,
    ) -> Result<UpdateOutcome> {
        let mut st = self.state.lock().unwrap();
        let old_managed = match &st.selection {
            Selection::Managed(generation) => Some(generation.clone()),
            _ => None,
        };
        let keep_existing_previous = old_managed.is_some() && !prior_managed_healthy;
        let next_previous_id = if keep_existing_previous {
            st.previous_gen.as_ref().map(|g| g.id.clone())
        } else {
            old_managed.as_ref().map(|g| g.id.clone())
        };
        let mut next_receipt = st.receipt.clone();
        next_receipt.previous_id = next_previous_id;
        next_receipt.active_id = Some(new_gen.id.clone());
        next_receipt.enrolled = true;
        next_receipt.last_checked_at_ms = Some((self.clock)());
        next_receipt.consecutive_failures = 0;
        if let Err(e) = persist_receipt(cli_dir, &next_receipt) {
            let _ = remove_generation(cli_dir, &new_gen.id);
            return Err(e);
        }
        let version = new_gen.version();
        let equivalent_external = matches!(st.selection, Selection::External { .. })
            && previous_version.as_ref().zip(version.as_ref()).is_some_and(
                |(previous, candidate)| {
                    compare_semver(previous, candidate) == Some(Ordering::Equal)
                },
            );
        st.discovery_epoch += 1;
        st.receipt = next_receipt;
        st.receipt_corrupt = false;
        st.failures = 0;
        if keep_existing_previous {
            if let Some(corrupted) = old_managed {
                st.retired.push(corrupted);
            }
        } else {
            if let Some(older) = st.previous_gen.take() {
                st.retired.push(older);
            }
            st.previous_gen = old_managed;
        }
        let deferred = std::mem::take(&mut st.deferred_retirement);
        st.retired.extend(deferred);
        st.selection = Selection::Managed(new_gen);
        if equivalent_external {
            Ok(UpdateOutcome::UpToDate { version })
        } else {
            Ok(UpdateOutcome::Updated {
                version,
                previous_version,
            })
        }
    }

    fn record_failure(&self) {
        let Some(cli_dir) = self.cli_dir.as_deref() else {
            return;
        };
        let mut st = self.state.lock().unwrap();
        st.failures = st.failures.saturating_add(1);
        // Until a successful check, replacing a corrupt receipt would authorize deleting its orphans on restart.
        if st.receipt_corrupt {
            return;
        }
        let mut next_receipt = st.receipt.clone();
        next_receipt.consecutive_failures = st.failures;
        match persist_receipt(cli_dir, &next_receipt) {
            Ok(()) => st.receipt = next_receipt,
            Err(e) => tracing::warn!("persisting Boat CLI receipt after failure: {e:#}"),
        }
    }

    pub(crate) fn collect_retired(&self) {
        let Some(cli_dir) = self.cli_dir.as_deref() else {
            return;
        };
        collect_retired(cli_dir, &mut self.state.lock().unwrap().retired);
    }

    fn notify_change(&self) {
        (self.on_change)();
    }
}

enum Admission<'a> {
    Wait(watch::Receiver<Option<InFlightResult>>),
    Lead(Selection, TransactionGuard<'a>),
}

fn automatic_updates_enabled(no_update: Option<&str>) -> bool {
    no_update != Some("1")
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
}

impl TransactionGuard<'_> {
    fn complete(mut self, result: InFlightResult, next_update: BoatCliUpdateState) {
        let tx = self.tx.take().expect("active transaction");
        {
            let mut st = self.manager.state.lock().unwrap();
            st.in_flight = None;
            st.update = next_update;
            let _ = tx.send(Some(result));
        }
        self.manager.notify_change();
    }
}

impl Drop for TransactionGuard<'_> {
    fn drop(&mut self) {
        let Some(tx) = self.tx.take() else { return };
        {
            let mut st = self.manager.state.lock().unwrap();
            st.in_flight = None;
            st.update = self.prior_update.clone();
            drop(tx);
        }
        self.manager.notify_change();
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
    if *shutdown.borrow() || shutdown.has_changed().is_err() {
        return true;
    }
    let sleep = tokio::time::sleep(duration);
    match wake {
        Some(notify) => {
            tokio::select! {
                _ = sleep => false,
                _ = notify.notified() => *shutdown.borrow(),
                res = shutdown.changed() => res.is_err() || *shutdown.borrow(),
            }
        }
        None => {
            tokio::select! {
                _ = sleep => false,
                res = shutdown.changed() => res.is_err() || *shutdown.borrow(),
            }
        }
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
