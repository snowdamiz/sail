use super::*;
use crate::boat::store::is_valid_generation_id;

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
    use crate::boat::{
        release::{asset_name, platform_id, sha256_hex},
        store::{BoatForward, EXE_NAME, load_generation, load_receipt},
    };
    use axum::{Router, extract::Query, routing::get};
    use std::collections::HashMap;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering as AtomicOrdering};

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
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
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

        let discover = |override_bin| {
            Manager::new_for_test(
                dir.path(),
                DiscoveryConfig {
                    override_bin,
                    ascii_bin: Some(ascii_bin.clone()),
                    path_bin: Some(path_bin.clone()),
                    download_base_url: DEFAULT_DOWNLOAD_BASE_URL.to_owned(),
                },
                Arc::new(|| 1000),
                Arc::new(|| {}),
            )
        };
        let mgr = discover(Some(dir.path().join("missing-override").into_os_string()));
        assert_eq!(mgr.status().management, BoatCliManagement::InvalidOverride);
        assert!(!mgr.is_available());

        let mgr = discover(Some(override_bin.clone().into_os_string()));
        assert_eq!(mgr.status().management, BoatCliManagement::Override);
        assert_eq!(mgr.acquire_lease().unwrap().path(), override_bin.as_path());

        let cli_dir = dir.path().join("cli");
        let prev_bin = cli_dir.join("generations").join("aaaa1111").join("boat");
        write_script(&prev_bin, &make_version_script("1.0.9", ""));
        persist_receipt(
            &cli_dir,
            &Receipt {
                active_id: Some("deadbeef".into()),
                previous_id: Some("aaaa1111".into()),
                enrolled: true,
                last_checked_at_ms: Some(100),
                consecutive_failures: 0,
            },
        )
        .unwrap();
        let mgr = discover(None);
        assert_eq!(mgr.status().management, BoatCliManagement::Managed);
        assert_eq!(mgr.acquire_lease().unwrap().path(), prev_bin.as_path());

        let sym_dir = cli_dir.join("generations").join("bbbb2222");
        std::fs::create_dir_all(&sym_dir).unwrap();
        std::os::unix::fs::symlink(&ascii_bin, sym_dir.join("boat")).unwrap();
        persist_receipt(
            &cli_dir,
            &Receipt {
                active_id: Some("bbbb2222".into()),
                previous_id: None,
                enrolled: true,
                last_checked_at_ms: None,
                consecutive_failures: 0,
            },
        )
        .unwrap();
        let mgr = discover(None);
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
if [ "$1" = "forward" ]; then exec sleep 60; fi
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
            &Receipt {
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
            },
            Arc::new(move || clock_read.load(AtomicOrdering::SeqCst)),
            Arc::new(|| {}),
        );
        mgr.probe_initial_version().await;
        assert_eq!(mgr.status().version.as_deref(), Some("1.0.1"));

        let gen1_lease = mgr.acquire_lease().unwrap();
        assert_eq!(gen1_lease.path(), gen1_bin.as_path());
        let mut child = tokio::process::Command::new(gen1_lease.path())
            .arg("forward")
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        assert!(child.try_wait().unwrap().is_none());
        let forward = BoatForward::new(child, gen1_lease);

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

        drop(forward);
        mgr.collect_retired();
        assert!(
            !gen1_dir.exists(),
            "retired generation should be removed once lease drops"
        );

        let out3 = mgr.update_now().await.unwrap();
        assert_eq!(
            out3,
            UpdateOutcome::UpToDate {
                version: Some("1.0.3".into())
            }
        );
    }

    #[tokio::test]
    async fn external_migration_respects_newer_version_without_downgrade() {
        let dir = tempfile::tempdir().unwrap();
        let ext_bin = dir.path().join("ext-boat");
        write_script(&ext_bin, &make_version_script("1.0.0", ""));

        let prod_script = make_version_script("1.1.0", "echo '{\"event\":\"up_to_date\"}'");
        let hits = Arc::new(AtomicUsize::new(0));
        let base =
            spawn_download_server(prod_script.into_bytes(), None, hits.clone(), Duration::ZERO)
                .await;

        let mgr = manager(dir.path(), base, Some(ext_bin.clone()));
        mgr.probe_initial_version().await;
        assert_eq!(mgr.status().version.as_deref(), Some("1.0.0"));
        write_script(&ext_bin, &make_version_script("1.2.0", ""));
        let out = mgr.update_now().await.unwrap();
        assert_eq!(
            out,
            UpdateOutcome::UpToDate {
                version: Some("1.2.0".into())
            }
        );
        assert_eq!(mgr.status().management, BoatCliManagement::External);
        assert_eq!(mgr.acquire_lease().unwrap().path(), ext_bin.as_path());

        write_script(&ext_bin, &make_version_script("1.1.0", ""));
        assert_eq!(
            mgr.update_now().await.unwrap(),
            UpdateOutcome::UpToDate {
                version: Some("1.1.0".into())
            }
        );
        assert_eq!(mgr.status().management, BoatCliManagement::Managed);
        assert_ne!(mgr.acquire_lease().unwrap().path(), ext_bin.as_path());
    }

    #[tokio::test]
    async fn unsupported_self_update_falls_back_to_verified_download_and_rejects_bad_sha() {
        let dir = tempfile::tempdir().unwrap();
        let cli_dir = dir.path().join("cli");
        let gen1_bin = cli_dir.join("generations").join("aaaa").join("boat");
        write_script(
            &gen1_bin,
            &make_version_script(
                "1.0.0",
                "echo 'unrecognized subcommand self-update' >&2; exit 2",
            ),
        );
        persist_receipt(
            &cli_dir,
            &Receipt {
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

        let mgr_bad = manager(dir.path(), bad_base, None);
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
        let mgr_good = manager(dir.path(), good_base, None);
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

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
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
        let mgr = manager(dir.path(), base, Some(ext_bin));
        let barrier = Arc::new(tokio::sync::Barrier::new(3));
        let launch = || {
            let mgr = mgr.clone();
            let barrier = barrier.clone();
            tokio::spawn(async move {
                barrier.wait().await;
                mgr.update_now().await
            })
        };
        let (r1, r2) = (launch(), launch());
        barrier.wait().await;
        assert_eq!(r1.await.unwrap().unwrap(), r2.await.unwrap().unwrap());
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
        let admitted = Arc::new(Notify::new());
        let signal = admitted.clone();
        let mgr = Manager::new_for_test(
            dir.path(),
            discovery(base, Some(ext_bin)),
            Arc::new(|| 1000),
            Arc::new(move || signal.notify_one()),
        );
        let mgr_bg = mgr.clone();
        let task = tokio::spawn(async move {
            let _ = mgr_bg.update_now().await;
        });
        tokio::time::timeout(Duration::from_secs(2), admitted.notified())
            .await
            .unwrap();
        assert_eq!(mgr.status().update, BoatCliUpdateState::Updating);
        task.abort();
        let _ = task.await;
        assert_eq!(mgr.status().update, BoatCliUpdateState::Idle);
    }
    fn discovery(base: String, external: Option<PathBuf>) -> DiscoveryConfig {
        DiscoveryConfig {
            override_bin: None,
            ascii_bin: external,
            path_bin: None,
            download_base_url: base,
        }
    }

    fn manager(dir: &Path, base: String, external: Option<PathBuf>) -> Arc<Manager> {
        Manager::new_for_test(
            dir,
            discovery(base, external),
            Arc::new(|| 1000),
            Arc::new(|| {}),
        )
    }

    fn seed(cli: &Path, active: &str, previous: Option<&str>, script: &str) -> PathBuf {
        let bin = cli.join("generations").join(active).join(EXE_NAME);
        write_script(&bin, script);
        persist_receipt(
            cli,
            &Receipt {
                active_id: Some(active.into()),
                previous_id: previous.map(str::to_owned),
                enrolled: true,
                consecutive_failures: 2,
                ..Receipt::default()
            },
        )
        .unwrap();
        bin
    }

    fn receipt(cli: &Path) -> Receipt {
        match load_receipt(cli) {
            ReceiptLoad::Loaded(receipt) => receipt,
            _ => panic!("expected readable receipt"),
        }
    }

    #[tokio::test]
    async fn promotion_is_not_an_orphan_and_receipt_failure_rolls_back() {
        let dir = tempfile::tempdir().unwrap();
        let cli = dir.path().join("cli");
        let current = seed(&cli, "aaaa", None, &make_version_script("1.0.0", ""));
        let mgr = manager(dir.path(), String::new(), None);
        let previous = mgr.state.lock().unwrap().receipt.clone();
        let stage = StagingDirGuard::create(&cli).unwrap();
        write_script(&stage.bin().unwrap(), &make_version_script("2.0.0", ""));
        std::fs::write(stage.bin().unwrap().with_extension("old"), "leftover").unwrap();
        let generation = promote_generation(&stage, "2.0.0".into()).await.unwrap();
        let promoted = generation.dir.clone();
        let collector = mgr.clone();
        std::thread::spawn(move || collector.collect_retired())
            .join()
            .unwrap();
        assert!(promoted.join(EXE_NAME).is_file());
        assert_eq!(std::fs::read_dir(&promoted).unwrap().count(), 1);
        std::fs::remove_file(cli.join("state.json")).unwrap();
        std::fs::create_dir(cli.join("state.json")).unwrap();
        assert!(
            mgr.commit_promoted_generation(&cli, generation, Some("1.0.0".into()), true)
                .is_err()
        );
        assert!(!promoted.exists());
        drop(stage);
        assert_eq!(std::fs::read_dir(cli.join("staging")).unwrap().count(), 0);
        assert_eq!(mgr.acquire_lease().unwrap().path(), current);
        assert_eq!(mgr.state.lock().unwrap().receipt, previous);
        assert!(mgr.commit_up_to_date(&cli, Some("1.0.0".into())).is_err());
        mgr.record_failure();
        assert_eq!(mgr.state.lock().unwrap().receipt, previous);
        std::fs::remove_dir(cli.join("state.json")).unwrap();
        let staged = StagingDirGuard::create(&cli).unwrap();
        write_script(&staged.bin().unwrap(), &make_version_script("2.0.0", ""));
        let generation = promote_generation(&staged, "2.0.0".into()).await.unwrap();
        mgr.commit_promoted_generation(&cli, generation, Some("1.0.0".into()), true)
            .unwrap();
        mgr.collect_retired();
        assert!(mgr.acquire_lease().unwrap().path().exists());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn shutdown_cancels_manual_download_and_coalesced_waiters() {
        let dir = tempfile::tempdir().unwrap();
        let external = dir.path().join("external");
        write_script(&external, &make_version_script("1.0.0", ""));
        let entered = Arc::new(Notify::new());
        let signal = entered.clone();
        let app = Router::new().route(
            "/api/boat/cli/download",
            get(move || {
                let signal = signal.clone();
                async move {
                    signal.notify_one();
                    std::future::pending::<String>().await
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let mgr = manager(dir.path(), base, Some(external.clone()));
        let launch = || {
            let mgr = mgr.clone();
            tokio::spawn(async move { mgr.update_now().await })
        };
        let leader = launch();
        tokio::time::timeout(Duration::from_secs(2), entered.notified())
            .await
            .unwrap();
        let waiter = mgr.update_now();
        tokio::pin!(waiter);
        assert!(futures_util::poll!(&mut waiter).is_pending());
        tokio::time::timeout(Duration::from_secs(2), mgr.shutdown())
            .await
            .unwrap();
        assert!(mgr.state.lock().unwrap().in_flight.is_none());
        assert!(matches!(
            leader.await.unwrap(),
            Err(UpdateError::Refused(_))
        ));
        assert!(matches!(waiter.await, Err(UpdateError::Refused(_))));
        assert!(matches!(
            mgr.update_now().await,
            Err(UpdateError::Refused(_))
        ));
        assert_eq!(mgr.status().update, BoatCliUpdateState::Idle);
        assert_eq!(mgr.acquire_lease().unwrap().path(), external);
        server.abort();
    }

    #[tokio::test]
    async fn shutdown_unwinds_staged_self_update() {
        let dir = tempfile::tempdir().unwrap();
        let cli = dir.path().join("cli");
        let ready = dir.path().join("child-ready");
        let body = format!("echo ready > '{}'; exec sleep 60", ready.display());
        let current = seed(&cli, "aaaa", None, &make_version_script("1.0.0", &body));
        let mgr = manager(dir.path(), String::new(), None);
        let updater = mgr.clone();
        let leader = tokio::spawn(async move { updater.update_now().await });
        tokio::time::timeout(Duration::from_secs(2), async {
            while !ready.is_file() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        tokio::time::timeout(Duration::from_secs(2), mgr.shutdown())
            .await
            .unwrap();
        assert_eq!(std::fs::read_dir(cli.join("staging")).unwrap().count(), 0);
        assert!(matches!(
            leader.await.unwrap(),
            Err(UpdateError::Refused(_))
        ));
        assert_eq!(mgr.acquire_lease().unwrap().path(), current);
        assert!(mgr.state.lock().unwrap().in_flight.is_none());
    }

    #[test]
    fn retired_generation_removal_retries_after_a_boundary_failure() {
        let dir = tempfile::tempdir().unwrap();
        let cli = dir.path().join("cli");
        let bin = seed(&cli, "aaaa", None, &make_version_script("1.0.0", ""));
        let generation = load_generation(&cli, "aaaa").unwrap();
        let real_dir = bin.parent().unwrap().to_owned();
        let moved = dir.path().join("moved");
        std::fs::rename(&real_dir, &moved).unwrap();
        std::os::unix::fs::symlink(&moved, &real_dir).unwrap();
        let mut retired = vec![generation];
        collect_retired(&cli, &mut retired);
        assert_eq!(retired.len(), 1);
        assert!(moved.join(EXE_NAME).exists());
        std::fs::remove_file(&real_dir).unwrap();
        std::fs::rename(&moved, &real_dir).unwrap();
        collect_retired(&cli, &mut retired);
        assert!(retired.is_empty());
        assert!(!real_dir.exists());
    }

    #[tokio::test]
    async fn receipt_recovery_preserves_corrupt_generations_and_reconciles_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let cli = dir.path().join("cli");
        let bin = seed(
            &cli,
            "aaaa",
            None,
            &make_version_script("1.0.0", "echo '{\"event\":\"up_to_date\"}'"),
        );
        std::fs::write(cli.join("state.json"), "truncated").unwrap();
        let corrupt = manager(dir.path(), "http://127.0.0.1:1".into(), None);
        assert!(bin.exists());
        assert!(corrupt.ensure_available().await.is_err());
        assert_eq!(
            std::fs::read_to_string(cli.join("state.json")).unwrap(),
            "truncated"
        );
        assert!(bin.exists());
        persist_receipt(
            &cli,
            &Receipt {
                active_id: Some("dead".into()),
                previous_id: Some("aaaa".into()),
                enrolled: true,
                ..Receipt::default()
            },
        )
        .unwrap();
        let fallback = manager(dir.path(), String::new(), None);
        assert_eq!(fallback.acquire_lease().unwrap().path(), bin);
        assert!(matches!(
            fallback.update_now().await.unwrap(),
            UpdateOutcome::UpToDate { .. }
        ));
        assert_eq!(receipt(&cli).active_id.as_deref(), Some("aaaa"));
        assert_eq!(receipt(&cli).previous_id, None);
        for alias in ["aaaa", "AAAA"] {
            persist_receipt(
                &cli,
                &Receipt {
                    active_id: Some("aaaa".into()),
                    previous_id: Some(alias.into()),
                    enrolled: true,
                    ..Receipt::default()
                },
            )
            .unwrap();
            let duplicate = manager(dir.path(), String::new(), None);
            assert!(duplicate.state.lock().unwrap().previous_gen.is_none());
            duplicate.update_now().await.unwrap();
            duplicate.collect_retired();
            assert!(bin.exists());
            assert_eq!(receipt(&cli).previous_id, None);
        }
        std::fs::write(cli.join("state.json"), "corrupt again").unwrap();
        let base = spawn_download_server(
            make_version_script("3.0.0", "").into_bytes(),
            None,
            Arc::new(AtomicUsize::new(0)),
            Duration::ZERO,
        )
        .await;
        let recovered = manager(dir.path(), base, None);
        assert!(bin.exists());
        recovered.ensure_available().await.unwrap();
        assert!(bin.exists());
        assert_eq!(recovered.status().version.as_deref(), Some("3.0.0"));
        assert_ne!(receipt(&cli).active_id.as_deref(), Some("aaaa"));
    }

    #[tokio::test]
    async fn managed_download_repairs_corruption_and_never_replaces_healthy_equal_or_newer_version()
    {
        let dir = tempfile::tempdir().unwrap();
        let cli = dir.path().join("cli");
        let body = "echo 'unknown command self-update' >&2; exit 2";
        let bin = seed(&cli, "aaaa", None, &make_version_script("2.0.0", body));
        for version in ["1.0.0", "2.0.0"] {
            let base = spawn_download_server(
                make_version_script(version, body).into_bytes(),
                None,
                Arc::new(AtomicUsize::new(0)),
                Duration::ZERO,
            )
            .await;
            let mgr = manager(dir.path(), base, None);
            assert_eq!(
                mgr.update_now().await.unwrap(),
                UpdateOutcome::UpToDate {
                    version: Some("2.0.0".into())
                }
            );
            assert_eq!(mgr.acquire_lease().unwrap().path(), bin);
            assert_eq!(
                std::fs::read_dir(cli.join("generations")).unwrap().count(),
                1
            );
        }
        let base = spawn_download_server(
            make_version_script("1.0.0", body).into_bytes(),
            None,
            Arc::new(AtomicUsize::new(0)),
            Duration::ZERO,
        )
        .await;
        let mgr = manager(dir.path(), base, None);
        mgr.probe_initial_version().await;
        write_script(&bin, "#!/nonexistent-interpreter\n");
        assert!(
            matches!(mgr.update_now().await.unwrap(), UpdateOutcome::Updated { version: Some(v), .. } if v == "1.0.0")
        );
        assert_ne!(mgr.acquire_lease().unwrap().path(), bin);
    }

    #[tokio::test]
    async fn staged_self_update_does_not_promote_equal_or_older_versions() {
        for candidate in ["1.0.0", "2.0.0"] {
            let dir = tempfile::tempdir().unwrap();
            let cli = dir.path().join("cli");
            let replacement = make_version_script(candidate, "");
            let body =
                format!("cat > \"$0\" <<'EOF'\n{replacement}EOF\necho '{{\"event\":\"updated\"}}'");
            let bin = seed(&cli, "aaaa", None, &make_version_script("2.0.0", &body));
            let mgr = manager(dir.path(), String::new(), None);
            assert_eq!(
                mgr.update_now().await.unwrap(),
                UpdateOutcome::UpToDate {
                    version: Some("2.0.0".into())
                }
            );
            assert_eq!(mgr.acquire_lease().unwrap().path(), bin);
            assert_eq!(receipt(&cli).consecutive_failures, 0);
            assert_eq!(
                std::fs::read_dir(cli.join("generations")).unwrap().count(),
                1
            );
        }
    }

    #[tokio::test]
    async fn discovery_refresh_and_managed_directory_boundaries() {
        let dir = tempfile::tempdir().unwrap();
        let cli = dir.path().join("cli");
        let external = dir.path().join("external");
        let mgr = manager(dir.path(), String::new(), Some(external.clone()));
        assert_eq!(mgr.status().management, BoatCliManagement::Missing);
        write_script(&external, &make_version_script("1.0.0", ""));
        mgr.refresh_discovery().await;
        assert_eq!(mgr.acquire_lease().unwrap().path(), external);
        let outside = dir.path().join("outside");
        let bin = outside.join("aaaa").join(EXE_NAME);
        write_script(&bin, &make_version_script("1.0.0", ""));
        std::fs::create_dir(&cli).unwrap();
        std::os::unix::fs::symlink(&outside, cli.join("generations")).unwrap();
        assert!(load_generation(&cli, "aaaa").is_none());
        assert!(remove_generation(&cli, "aaaa").is_err());
        assert!(bin.exists());
        let stage = StagingDirGuard::create(&cli).unwrap();
        write_script(&stage.bin().unwrap(), &make_version_script("2.0.0", ""));
        assert!(promote_generation(&stage, "2.0.0".into()).await.is_err());
        drop(stage);
        std::fs::remove_file(cli.join("generations")).unwrap();
        std::fs::create_dir(cli.join("generations")).unwrap();
        std::os::unix::fs::symlink(outside.join("aaaa"), cli.join("generations/aaaa")).unwrap();
        assert!(load_generation(&cli, "aaaa").is_none());
        assert!(remove_generation(&cli, "aaaa").is_err());
        assert!(bin.exists());
        let staging = cli.join("staging");
        std::fs::create_dir_all(&staging).unwrap();
        write_script(&staging.join("stray"), "");
        std::os::unix::fs::symlink(&outside, staging.join("link")).unwrap();
        std::fs::create_dir(staging.join("old")).unwrap();
        initialize(&cli);
        assert_eq!(std::fs::read_dir(staging).unwrap().count(), 0);
        assert!(bin.exists());
    }

    #[tokio::test]
    async fn discovery_refresh_preserves_healthy_managed_and_recovers_invalid_override() {
        let dir = tempfile::tempdir().unwrap();
        let cli = dir.path().join("cli");
        let bin = seed(&cli, "aaaa", None, &make_version_script("2.0.0", ""));
        let external = dir.path().join("external");
        let mgr = manager(dir.path(), String::new(), Some(external.clone()));
        write_script(&external, &make_version_script("1.0.0", ""));
        mgr.refresh_discovery().await;
        assert_eq!(mgr.status().management, BoatCliManagement::Managed);
        write_script(&bin, "#!/nonexistent-interpreter\n");
        mgr.refresh_discovery().await;
        assert_eq!(mgr.status().management, BoatCliManagement::External);
        let override_bin = dir.path().join("override");
        let mut config = discovery(String::new(), None);
        config.override_bin = Some(override_bin.clone().into_os_string());
        let mgr = Manager::new_for_test(dir.path(), config, Arc::new(|| 1000), Arc::new(|| {}));
        assert_eq!(mgr.status().management, BoatCliManagement::InvalidOverride);
        write_script(&override_bin, &make_version_script("3.0.0", ""));
        mgr.refresh_discovery().await;
        assert_eq!(mgr.acquire_lease().unwrap().path(), override_bin);
        assert!(!mgr.status().auto_update);
    }

    #[tokio::test]
    async fn background_update_does_not_wake_itself_and_disabled_maintenance_exits() {
        use futures_util::FutureExt;
        let dir = tempfile::tempdir().unwrap();
        let cli = dir.path().join("cli");
        seed(
            &cli,
            "aaaa",
            None,
            &make_version_script("1.0.0", "echo '{\"event\":\"up_to_date\"}'"),
        );
        let mgr = manager(dir.path(), String::new(), None);
        let interval = Duration::from_secs(3600);
        assert!(matches!(
            mgr.maintenance_decision(interval),
            MaintenanceDecision::RunNow
        ));
        mgr.run_single_flight(UpdateTrigger::Background)
            .await
            .unwrap();
        assert!(mgr.wake_maintenance.notified().now_or_never().is_none());
        assert!(
            matches!(mgr.maintenance_decision(interval), MaintenanceDecision::Wait(delay) if delay == interval)
        );
        let disabled = Manager::new_inner(
            Some(cli),
            discovery(String::new(), None),
            Arc::new(|| 1000),
            Arc::new(|| {}),
            false,
            automatic_updates_enabled(Some("1")),
        );
        assert!(!disabled.status().auto_update);
        let (_tx, rx) = watch::channel(false);
        tokio::time::timeout(
            Duration::from_secs(2),
            disabled.run_maintenance(Some(interval), rx),
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn damaged_active_falls_back_to_healthy_previous_on_startup_probe() {
        let dir = tempfile::tempdir().unwrap();
        let cli = dir.path().join("cli");
        let prev = cli.join("generations").join("aaaa").join(EXE_NAME);
        write_script(&prev, &make_version_script("1.0.0", ""));
        let broken = seed(&cli, "bbbb", Some("aaaa"), "#!/nonexistent-interpreter\n");
        let mgr = manager(dir.path(), String::new(), None);
        let receipt_path = cli.join("state.json");
        let original = receipt(&cli);
        std::fs::remove_file(&receipt_path).unwrap();
        std::fs::create_dir(&receipt_path).unwrap();
        mgr.probe_initial_version().await;
        mgr.collect_retired();
        assert_eq!(mgr.acquire_lease().unwrap().path(), broken);
        assert_eq!(mgr.state.lock().unwrap().receipt, original);
        assert!(broken.exists() && prev.exists());
        std::fs::remove_dir(&receipt_path).unwrap();
        persist_receipt(&cli, &original).unwrap();
        mgr.probe_initial_version().await;
        assert_eq!(mgr.status().management, BoatCliManagement::Managed);
        assert_eq!(mgr.status().version.as_deref(), Some("1.0.0"));
        assert_eq!(mgr.acquire_lease().unwrap().path(), prev);
        assert!(mgr.state.lock().unwrap().previous_gen.is_none());
        mgr.collect_retired();
        assert!(broken.exists());
        assert_eq!(receipt(&cli).active_id.as_deref(), Some("aaaa"));
        assert_eq!(receipt(&cli).previous_id, None);
    }

    #[tokio::test]
    async fn damaged_active_without_rollback_repairs_via_ensure_available_with_no_update() {
        let dir = tempfile::tempdir().unwrap();
        let cli = dir.path().join("cli");
        let prev = cli.join("generations/aaaa").join(EXE_NAME);
        write_script(&prev, "#!/bin/sh\nexit 1\n");
        let broken = seed(&cli, "bbbb", Some("aaaa"), "#!/bin/sh\nexit 1\n");
        let base = spawn_download_server(
            make_version_script("1.2.0", "").into_bytes(), None, Arc::new(AtomicUsize::new(0)), Duration::ZERO,
        ).await;
        let mgr = Manager::new_inner(
            Some(cli.clone()), discovery(base, None), Arc::new(|| 1000), Arc::new(|| {}), false, automatic_updates_enabled(Some("1")),
        );
        let original = receipt(&cli);
        mgr.probe_initial_version().await;
        mgr.collect_retired();
        assert!(!mgr.is_available());
        assert_eq!(receipt(&cli), original);
        assert!(broken.exists() && prev.exists());
        let mgr = Manager::new_inner(Some(cli.clone()), mgr.discovery.clone(), Arc::new(|| 1000), Arc::new(|| {}), false, false);
        let (tx, rx) = watch::channel(None);
        mgr.state.lock().unwrap().in_flight = Some(rx);
        let setup = mgr.ensure_available();
        tokio::pin!(setup);
        assert!(futures_util::poll!(&mut setup).is_pending());
        mgr.state.lock().unwrap().in_flight = None;
        tx.send(Some(Err(UpdateError::Failed("transient".into())))).unwrap();
        setup.await.unwrap();
        assert!(!mgr.status().auto_update);
        assert!(mgr.is_available());
        assert_eq!(mgr.status().management, BoatCliManagement::Managed);
        assert_eq!(mgr.status().version.as_deref(), Some("1.2.0"));
        assert!(!broken.exists() && !prev.exists());
    }

    #[tokio::test]
    async fn repairing_corrupted_active_preserves_healthy_previous_rollback() {
        let dir = tempfile::tempdir().unwrap();
        let cli = dir.path().join("cli");
        let prev = cli.join("generations").join("aaaa").join(EXE_NAME);
        write_script(&prev, &make_version_script("1.0.0", ""));
        let active = seed(&cli, "bbbb", Some("aaaa"), &make_version_script("2.0.0", ""));
        let base = spawn_download_server(
            make_version_script("2.1.0", "").into_bytes(), None, Arc::new(AtomicUsize::new(0)), Duration::ZERO,
        ).await;
        let mgr = manager(dir.path(), base, None);
        mgr.probe_initial_version().await;
        write_script(&active, "#!/nonexistent-interpreter\n");
        let out = mgr.update_now().await.unwrap();
        assert_eq!(out, UpdateOutcome::Updated { version: Some("2.1.0".into()), previous_version: None });
        assert_eq!(mgr.status().version.as_deref(), Some("2.1.0"));
        assert_eq!(mgr.state.lock().unwrap().previous_gen.as_ref().map(|g| g.id.as_str()), Some("aaaa"));
        assert_eq!(receipt(&cli).previous_id.as_deref(), Some("aaaa"));
        assert!(prev.exists());
        assert!(!active.parent().unwrap().exists());
    }

    #[tokio::test]
    async fn refresh_discovery_reprobes_in_place_upgraded_external_and_override() {
        let dir = tempfile::tempdir().unwrap();
        for is_override in [false, true] {
            let bin = dir.path().join(if is_override { "override-boat" } else { "ext-boat" });
            write_script(&bin, &make_version_script("1.0.0", ""));
            let changes = Arc::new(AtomicUsize::new(0));
            let bump = changes.clone();
            let mut cfg = discovery(String::new(), (!is_override).then(|| bin.clone()));
            if is_override { cfg.override_bin = Some(bin.clone().into_os_string()); }
            let mgr = Manager::new_for_test(dir.path(), cfg, Arc::new(|| 1000), Arc::new(move || { bump.fetch_add(1, AtomicOrdering::SeqCst); }));
            mgr.probe_initial_version().await;
            assert_eq!(mgr.status().version.as_deref(), Some("1.0.0"));
            let before = changes.load(AtomicOrdering::SeqCst);
            write_script(&bin, &make_version_script("1.1.0", ""));
            mgr.refresh_discovery().await;
            assert_eq!(mgr.status().version.as_deref(), Some("1.1.0"));
            assert!(changes.load(AtomicOrdering::SeqCst) > before);
            let marker = bin.with_extension("started");
            let release = bin.with_extension("release");
            write_script(&bin, &format!("#!/bin/sh\nif [ ! -f '{0}' ]; then touch '{0}'; while [ ! -f '{1}' ]; do sleep 0.01; done; echo boat 1.2.0; else echo boat 1.3.0; fi\n", marker.display(), release.display()));
            let stale = tokio::spawn({ let mgr = mgr.clone(); async move { mgr.refresh_discovery().await } });
            tokio::time::timeout(Duration::from_secs(2), async { while !marker.exists() { tokio::time::sleep(Duration::from_millis(5)).await; } }).await.unwrap();
            mgr.refresh_discovery().await;
            std::fs::write(release, "").unwrap();
            stale.await.unwrap();
            assert_eq!(mgr.status().version.as_deref(), Some("1.3.0"));
        }
    }
}

#[tokio::test]
async fn closed_or_signalled_watch_terminates_maintenance_sleep() {
    let (tx, mut rx) = watch::channel(false);
    drop(tx);
    assert!(sleep_or_shutdown(Duration::from_secs(3600), &mut rx, Some(&Notify::new())).await);
    let (_tx, mut rx) = watch::channel(true);
    assert!(sleep_or_shutdown(Duration::from_secs(3600), &mut rx, None).await);
    for (failures, seconds) in [(1, 300), (2, 900), (3, 3600), (20, 3600)] {
        let delay = backoff_with_jitter(failures);
        assert!(
            delay >= Duration::from_secs(seconds) && delay < Duration::from_secs(seconds * 11 / 10)
        );
    }
}
