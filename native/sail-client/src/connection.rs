//! Multi-environment connection catalog, route ranking, TLS downgrade protection,
//! identity & scope verification, T3 Connect cloud account switching, and revocation state.
//!
//! Mirrors `packages/client-runtime/src/connection/{catalog.ts,routes.ts,supervisor.ts}`.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::wire::{SCOPE_ORCHESTRATION_OPERATE, SCOPE_ORCHESTRATION_READ};

pub const RELAY_ROUTE_ID: &str = "relay";
pub const PRIMARY_ROUTE_ID: &str = "primary";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RouteKind {
    Loopback,
    Lan,
    Tailnet,
    Vpn,
    Public,
    Ssh,
    Relay,
}

impl RouteKind {
    /// Exact priority rank from `packages/client-runtime/src/connection/routes.ts`.
    pub fn rank(self) -> u8 {
        match self {
            Self::Loopback => 0,
            Self::Lan => 1,
            Self::Tailnet | Self::Vpn => 2,
            Self::Public => 3,
            Self::Ssh => 4,
            Self::Relay => 5,
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Loopback => "loopback",
            Self::Lan => "lan",
            Self::Tailnet => "tailnet",
            Self::Vpn => "vpn",
            Self::Public => "public",
            Self::Ssh => "ssh",
            Self::Relay => "relay",
        }
    }

    pub fn is_direct(self) -> bool {
        !matches!(self, Self::Relay)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshTargetConfig {
    pub alias: String,
    pub hostname: String,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub remote_port: Option<u16>,
}

impl SshTargetConfig {
    pub fn key(&self) -> String {
        let user = self.username.as_deref().unwrap_or("");
        let port = self.port.unwrap_or(22);
        format!("{user}@{}:{port}", self.hostname.to_ascii_lowercase())
    }

    pub fn display_label(&self) -> String {
        match &self.username {
            Some(user) if !user.is_empty() => format!("SSH {user}@{}", self.hostname),
            _ => format!("SSH {}", self.hostname),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RouteTransport {
    Primary {
        #[serde(rename = "httpBaseUrl")]
        http_base_url: String,
        #[serde(rename = "wsBaseUrl")]
        ws_base_url: String,
    },
    Bearer {
        #[serde(rename = "connectionId")]
        connection_id: String,
        #[serde(rename = "httpBaseUrl")]
        http_base_url: String,
        #[serde(rename = "wsBaseUrl")]
        ws_base_url: String,
        #[serde(default)]
        learned: bool,
        /// `"t3-connect"` when authorized via relay cloud session.
        #[serde(default)]
        authorization: Option<String>,
        /// `"tailscale"` when explicitly discovered/tagged on tailnet.
        #[serde(default)]
        network: Option<String>,
    },
    Ssh {
        #[serde(rename = "connectionId")]
        connection_id: String,
        target: SshTargetConfig,
        /// Local forwarded URL once SSH tunnel is established.
        #[serde(rename = "forwardedHttpBaseUrl", default)]
        forwarded_http_base_url: Option<String>,
    },
    Relay {
        #[serde(rename = "relayBaseUrl")]
        relay_base_url: String,
        #[serde(rename = "accountId")]
        account_id: String,
        #[serde(rename = "hostId")]
        host_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionRoute {
    pub id: String,
    pub transport: RouteTransport,
    /// When a learned route borrows a paired credential from another route, records the source route ID.
    #[serde(default)]
    pub credential_route_id: Option<String>,
}

impl ConnectionRoute {
    pub fn primary(http_base_url: impl Into<String>) -> Self {
        let http = normalize_base_url(&http_base_url.into());
        let ws = http_to_ws_base(&http);
        Self {
            id: PRIMARY_ROUTE_ID.to_owned(),
            transport: RouteTransport::Primary {
                http_base_url: http,
                ws_base_url: ws,
            },
            credential_route_id: None,
        }
    }

    pub fn bearer(
        connection_id: impl Into<String>,
        http_base_url: impl Into<String>,
        network: Option<String>,
    ) -> Self {
        let id = connection_id.into();
        let http = normalize_base_url(&http_base_url.into());
        let ws = http_to_ws_base(&http);
        Self {
            id: id.clone(),
            transport: RouteTransport::Bearer {
                connection_id: id,
                http_base_url: http,
                ws_base_url: ws,
                learned: false,
                authorization: None,
                network,
            },
            credential_route_id: None,
        }
    }

    pub fn ssh(connection_id: impl Into<String>, target: SshTargetConfig) -> Self {
        let id = connection_id.into();
        Self {
            id: id.clone(),
            transport: RouteTransport::Ssh {
                connection_id: id,
                target,
                forwarded_http_base_url: None,
            },
            credential_route_id: None,
        }
    }

    pub fn relay(
        relay_base_url: impl Into<String>,
        account_id: impl Into<String>,
        host_id: impl Into<String>,
    ) -> Self {
        Self {
            id: RELAY_ROUTE_ID.to_owned(),
            transport: RouteTransport::Relay {
                relay_base_url: normalize_base_url(&relay_base_url.into()),
                account_id: account_id.into(),
                host_id: host_id.into(),
            },
            credential_route_id: None,
        }
    }

    pub fn http_base_url(&self) -> Option<&str> {
        match &self.transport {
            RouteTransport::Primary { http_base_url, .. }
            | RouteTransport::Bearer { http_base_url, .. } => Some(http_base_url.as_str()),
            RouteTransport::Ssh {
                forwarded_http_base_url,
                ..
            } => forwarded_http_base_url.as_deref(),
            RouteTransport::Relay { relay_base_url, .. } => Some(relay_base_url.as_str()),
        }
    }

    pub fn is_learned(&self) -> bool {
        matches!(
            &self.transport,
            RouteTransport::Bearer { learned: true, .. }
        )
    }

    pub fn is_t3_connect_authorized(&self) -> bool {
        match &self.transport {
            RouteTransport::Relay { .. } => true,
            RouteTransport::Bearer {
                authorization: Some(auth),
                ..
            } => auth == "t3-connect",
            _ => false,
        }
    }

    pub fn kind(&self) -> RouteKind {
        match &self.transport {
            RouteTransport::Relay { .. } => RouteKind::Relay,
            RouteTransport::Ssh { .. } => RouteKind::Ssh,
            RouteTransport::Primary { http_base_url, .. } => {
                classify_url_host(http_base_url, false)
            }
            RouteTransport::Bearer {
                http_base_url,
                network,
                ..
            } => classify_url_host(http_base_url, network.as_deref() == Some("tailscale")),
        }
    }

    pub fn display_label(&self) -> String {
        match self.kind() {
            RouteKind::Relay => "T3 Connect".to_owned(),
            RouteKind::Loopback => "This device".to_owned(),
            RouteKind::Lan => "LAN".to_owned(),
            RouteKind::Tailnet => {
                if self
                    .http_base_url()
                    .is_some_and(|url| url.starts_with("https:"))
                {
                    "Tailscale HTTPS".to_owned()
                } else {
                    "Tailscale".to_owned()
                }
            }
            RouteKind::Vpn => "VPN".to_owned(),
            RouteKind::Ssh => match &self.transport {
                RouteTransport::Ssh { target, .. } => target.display_label(),
                _ => "SSH".to_owned(),
            },
            RouteKind::Public => self
                .http_base_url()
                .and_then(|raw| Url::parse(raw).ok())
                .and_then(|u| u.host_str().map(ToOwned::to_owned))
                .unwrap_or_else(|| "Remote link".to_owned()),
        }
    }

    /// True if this address is bound to the same host across network changes (HTTPS or loopback).
    pub fn keeps_its_host(&self) -> bool {
        if self
            .http_base_url()
            .is_some_and(|url| url.starts_with("https:"))
        {
            return true;
        }
        self.kind() == RouteKind::Loopback
    }

    pub fn effective_credential_route_id(&self) -> &str {
        self.credential_route_id.as_deref().unwrap_or(&self.id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportedEndpoint {
    pub http_base_url: String,
    #[serde(default)]
    pub kind: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoatHostInfo {
    pub machine_id: String,
    pub machine_name: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub forwarded_thread_id: Option<String>,
    #[serde(default)]
    pub wake_supported: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionCatalogEntry {
    pub environment_id: String,
    pub label: String,
    pub routes: Vec<ConnectionRoute>,
    #[serde(default)]
    pub active_route_id: Option<String>,
    #[serde(default)]
    pub revoked: bool,
    #[serde(default)]
    pub revoked_reason: Option<String>,
    #[serde(default)]
    pub granted_scopes: Vec<String>,
    #[serde(default)]
    pub cloud_account_id: Option<String>,
    #[serde(default)]
    pub boat: Option<BoatHostInfo>,
    #[serde(default)]
    pub last_connected_at_ms: Option<u64>,
}

impl ConnectionCatalogEntry {
    pub fn primary_route(&self) -> Option<&ConnectionRoute> {
        if let Some(active_id) = &self.active_route_id
            && let Some(route) = self.routes.iter().find(|r| &r.id == active_id)
            && !sends_token_in_clear(&self.routes, route, None)
        {
            return Some(route);
        }
        self.usable_routes().into_iter().next()
    }

    pub fn usable_routes(&self) -> Vec<&ConnectionRoute> {
        self.routes
            .iter()
            .filter(|route| !sends_token_in_clear(&self.routes, route, None))
            .collect()
    }

    pub fn has_direct_route(&self) -> bool {
        self.routes
            .iter()
            .any(|r| !r.is_learned() && r.kind().is_direct())
    }

    pub fn has_relay_route(&self) -> bool {
        self.routes
            .iter()
            .any(|r| matches!(r.transport, RouteTransport::Relay { .. }))
    }

    pub fn upsert_route(&mut self, route: ConnectionRoute) {
        self.routes = upsert_route(&self.routes, route);
    }

    pub fn mark_revoked(&mut self, reason: impl Into<String>) {
        self.revoked = true;
        self.revoked_reason = Some(reason.into());
    }

    pub fn clear_revoked(&mut self) {
        self.revoked = false;
        self.revoked_reason = None;
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudAccountState {
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub relay_base_url: Option<String>,
}

impl CloudAccountState {
    pub fn is_signed_in(&self) -> bool {
        self.account_id.as_deref().is_some_and(|id| !id.is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayHostRegistration {
    pub environment_id: String,
    pub label: String,
    pub host_id: String,
    pub relay_base_url: String,
    #[serde(default)]
    pub direct_endpoints: Vec<ReportedEndpoint>,
}

/// Persistent multi-environment connection catalog document.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionCatalogDocument {
    #[serde(default)]
    pub active_environment_id: Option<String>,
    #[serde(default)]
    pub cloud_account: CloudAccountState,
    #[serde(default)]
    pub entries: Vec<ConnectionCatalogEntry>,
}

impl ConnectionCatalogDocument {
    pub fn get(&self, environment_id: &str) -> Option<&ConnectionCatalogEntry> {
        self.entries
            .iter()
            .find(|entry| entry.environment_id == environment_id)
    }

    pub fn get_mut(&mut self, environment_id: &str) -> Option<&mut ConnectionCatalogEntry> {
        self.entries
            .iter_mut()
            .find(|entry| entry.environment_id == environment_id)
    }

    pub fn active_entry(&self) -> Option<&ConnectionCatalogEntry> {
        self.active_environment_id
            .as_deref()
            .and_then(|id| self.get(id))
            .or_else(|| self.entries.first())
    }

    /// Inserts or updates a paired environment route while preserving existing alternate routes.
    pub fn upsert_direct_environment(
        &mut self,
        environment_id: impl Into<String>,
        label: impl Into<String>,
        route: ConnectionRoute,
        granted_scopes: Vec<String>,
    ) -> &ConnectionCatalogEntry {
        let env_id = environment_id.into();
        let label = label.into();
        let route_id = route.id.clone();
        if let Some(pos) = self.entries.iter().position(|e| e.environment_id == env_id) {
            let entry = &mut self.entries[pos];
            if !label.is_empty() {
                entry.label = label;
            }
            entry.upsert_route(route);
            entry.active_route_id = Some(route_id);
            entry.clear_revoked();
            if !granted_scopes.is_empty() {
                entry.granted_scopes = granted_scopes;
            }
            &self.entries[pos]
        } else {
            self.entries.push(ConnectionCatalogEntry {
                environment_id: env_id.clone(),
                label,
                routes: vec![route],
                active_route_id: Some(route_id),
                revoked: false,
                revoked_reason: None,
                granted_scopes,
                cloud_account_id: None,
                boat: None,
                last_connected_at_ms: None,
            });
            if self.active_environment_id.is_none() {
                self.active_environment_id = Some(env_id);
            }
            self.entries.last().expect("entry just pushed")
        }
    }

    /// Switches the active T3 Connect cloud account and reconciles relay registrations.
    ///
    /// Critical invariant (verified by P06 `env-cloud` lane):
    /// - Relay-only environments belonging to the previous cloud account are removed.
    /// - Hybrid environments (direct + relay) lose only their relay route and relay-learned routes,
    ///   keeping all direct (local, LAN, Tailscale, Public, SSH) routes intact!
    /// - New account's relay registrations are added or attached as relay routes.
    pub fn switch_cloud_account(
        &mut self,
        next_account: CloudAccountState,
        next_relay_hosts: Vec<RelayHostRegistration>,
        allow_insecure_learned: bool,
    ) {
        let next_account_id = next_account.account_id.clone();
        self.cloud_account = next_account;

        // 1. Strip relay routes and t3-connect learned routes from all existing entries.
        // Drop entries that have no direct routes remaining.
        self.entries.retain_mut(|entry| {
            entry
                .routes
                .retain(|route| !route.is_t3_connect_authorized());
            if entry.routes.is_empty() {
                return false;
            }
            entry.cloud_account_id = None;
            if entry
                .active_route_id
                .as_deref()
                .is_some_and(|id| !entry.routes.iter().any(|r| r.id == id))
            {
                entry.active_route_id = entry.usable_routes().first().map(|r| r.id.clone());
            }
            true
        });

        // 2. Apply the new account's relay host registrations.
        if let Some(account_id) = next_account_id {
            for host in next_relay_hosts {
                let relay_route =
                    ConnectionRoute::relay(&host.relay_base_url, &account_id, &host.host_id);
                if let Some(existing) = self.get_mut(&host.environment_id) {
                    existing.upsert_route(relay_route.clone());
                    existing.cloud_account_id = Some(account_id.clone());
                    if !host.direct_endpoints.is_empty()
                        && let Some(merged) = merge_learned_routes(
                            existing,
                            &relay_route,
                            &host.direct_endpoints,
                            allow_insecure_learned,
                        )
                    {
                        existing.routes = merged;
                    }
                } else {
                    let mut entry = ConnectionCatalogEntry {
                        environment_id: host.environment_id.clone(),
                        label: host.label.clone(),
                        routes: vec![relay_route.clone()],
                        active_route_id: Some(relay_route.id.clone()),
                        revoked: false,
                        revoked_reason: None,
                        granted_scopes: vec![
                            SCOPE_ORCHESTRATION_READ.to_owned(),
                            SCOPE_ORCHESTRATION_OPERATE.to_owned(),
                        ],
                        cloud_account_id: Some(account_id.clone()),
                        boat: None,
                        last_connected_at_ms: None,
                    };
                    if !host.direct_endpoints.is_empty()
                        && let Some(merged) = merge_learned_routes(
                            &entry,
                            &relay_route,
                            &host.direct_endpoints,
                            allow_insecure_learned,
                        )
                    {
                        entry.routes = merged;
                    }
                    self.entries.push(entry);
                }
            }
        }

        // 3. Ensure active_environment_id still points to a valid entry.
        if let Some(active) = &self.active_environment_id
            && !self.entries.iter().any(|e| &e.environment_id == active)
        {
            self.active_environment_id = self.entries.first().map(|e| e.environment_id.clone());
        }
    }

    pub fn revoke_environment(&mut self, environment_id: &str, reason: impl Into<String>) -> bool {
        if let Some(entry) = self.get_mut(environment_id) {
            entry.mark_revoked(reason);
            true
        } else {
            false
        }
    }

    pub fn remove_environment(&mut self, environment_id: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.environment_id != environment_id);
        if self.active_environment_id.as_deref() == Some(environment_id) {
            self.active_environment_id = self.entries.first().map(|e| e.environment_id.clone());
        }
        self.entries.len() < before
    }
}

/// Host classification matching `packages/shared/src/hostClassification.ts`.
pub fn is_local_loopback_host(host: &str) -> bool {
    let trimmed = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    if trimmed == "localhost" || trimmed.ends_with(".localhost") {
        return true;
    }
    if let Ok(ip) = trimmed.parse::<IpAddr>() {
        return ip.is_loopback();
    }
    false
}

pub fn is_tailnet_host(host: &str) -> bool {
    let trimmed = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    if trimmed.ends_with(".ts.net") || trimmed.ends_with(".tailscale.net") {
        return true;
    }
    if let Ok(IpAddr::V6(v6)) = trimmed.parse::<IpAddr>() {
        let segs = v6.segments();
        // Tailscale IPv6 ULA prefix fd7a:115c:a1e0::/48
        return segs[0] == 0xfd7a && segs[1] == 0x115c && segs[2] == 0xa1e0;
    }
    false
}

/// RFC 6598 Shared Address Space `100.64.0.0/10` (used by Tailscale/CGNAT/VPNs).
pub fn is_shared_address_space_host(host: &str) -> bool {
    let trimmed = host.trim().trim_start_matches('[').trim_end_matches(']');
    if let Ok(IpAddr::V4(v4)) = trimmed.parse::<IpAddr>() {
        let octets = v4.octets();
        return octets[0] == 100 && (octets[1] & 0b1100_0000) == 64;
    }
    false
}

pub fn is_private_network_host(host: &str) -> bool {
    let trimmed = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    if trimmed.ends_with(".local") || trimmed.ends_with(".lan") || trimmed.ends_with(".home.arpa") {
        return true;
    }
    match trimmed.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => v4.is_private() || v4.is_link_local(),
        Ok(IpAddr::V6(v6)) => {
            let segs = v6.segments();
            (segs[0] & 0xfe00) == 0xfc00 || (segs[0] & 0xffc0) == 0xfe80
        }
        Err(_) => false,
    }
}

pub fn classify_url_host(raw_url: &str, tailscale_hint: bool) -> RouteKind {
    let Ok(url) = Url::parse(raw_url) else {
        return RouteKind::Public;
    };
    let Some(host) = url.host_str() else {
        return RouteKind::Public;
    };
    if is_local_loopback_host(host) {
        return RouteKind::Loopback;
    }
    if tailscale_hint || is_tailnet_host(host) {
        return RouteKind::Tailnet;
    }
    if is_shared_address_space_host(host) {
        return RouteKind::Vpn;
    }
    if is_private_network_host(host) {
        return RouteKind::Lan;
    }
    RouteKind::Public
}

pub fn normalize_base_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    format!("{trimmed}/")
}

pub fn http_to_ws_base(http_base_url: &str) -> String {
    if let Some(rest) = http_base_url.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = http_base_url.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        http_base_url.to_owned()
    }
}

/// Inserts `route` in exact `RouteKind::rank()` priority order.
pub fn insert_route(
    routes: &[ConnectionRoute],
    route: ConnectionRoute,
    ahead_of_same_kind: bool,
) -> Vec<ConnectionRoute> {
    let kind = route.kind();
    let rank = kind.rank();
    let mut out = routes.to_vec();
    let index = out.iter().position(|existing| {
        let existing_kind = existing.kind();
        existing_kind.rank() > rank || (ahead_of_same_kind && existing_kind == kind)
    });
    match index {
        Some(idx) => out.insert(idx, route),
        None => out.push(route),
    }
    out
}

pub fn upsert_route(routes: &[ConnectionRoute], route: ConnectionRoute) -> Vec<ConnectionRoute> {
    if let Some(pos) = routes.iter().position(|existing| existing.id == route.id) {
        let mut out = routes.to_vec();
        out[pos] = route;
        out
    } else {
        insert_route(routes, route, true)
    }
}

fn token_allows_plain_http(routes: &[ConnectionRoute], credential_id: &str) -> bool {
    routes
        .iter()
        .find(|r| r.id == credential_id)
        .is_some_and(|r| {
            r.http_base_url()
                .is_some_and(|url| url.starts_with("http:"))
                && matches!(r.kind(), RouteKind::Lan | RouteKind::Public)
        })
}

/// Mirrors `sendsTokenInClear` in `packages/client-runtime/src/connection/routes.ts`:
/// prevents sending a token paired over HTTPS/loopback/tailnet over plain HTTP outside the tailnet.
pub fn sends_token_in_clear(
    routes: &[ConnectionRoute],
    route: &ConnectionRoute,
    tailscale_override: Option<bool>,
) -> bool {
    let RouteTransport::Bearer {
        http_base_url,
        authorization,
        network,
        ..
    } = &route.transport
    else {
        return false;
    };
    if authorization.as_deref() == Some("t3-connect") {
        return false;
    }
    let is_tailscale = tailscale_override.unwrap_or(network.as_deref() == Some("tailscale"));
    if is_tailscale || !http_base_url.starts_with("http:") {
        return false;
    }
    let cred_id = route.effective_credential_route_id();
    cred_id != route.id && !token_allows_plain_http(routes, cred_id)
}

/// Mirrors `mergeLearnedRoutes`: learns shareable endpoints reported by a connected host
/// without ever adding loopback addresses or downgrading a paired token to plain HTTP.
pub fn merge_learned_routes(
    entry: &ConnectionCatalogEntry,
    active_route: &ConnectionRoute,
    reported: &[ReportedEndpoint],
    allow_insecure: bool,
) -> Option<Vec<ConnectionRoute>> {
    let authorization = if active_route.is_t3_connect_authorized() {
        Some("t3-connect".to_owned())
    } else {
        None
    };
    let shared_credential = if authorization.is_none() {
        match &active_route.transport {
            RouteTransport::Bearer { .. } => {
                Some(active_route.effective_credential_route_id().to_owned())
            }
            _ => return None,
        }
    } else {
        None
    };

    let mut reported_urls: HashMap<String, Url> = HashMap::new();
    let mut tailscale_origins: HashSet<String> = HashSet::new();
    for endpoint in reported {
        let Ok(url) = Url::parse(&endpoint.http_base_url) else {
            continue;
        };
        if !matches!(url.scheme(), "http" | "https") {
            continue;
        }
        if url.scheme() == "http" && !allow_insecure {
            continue;
        }
        let Some(host) = url.host_str() else {
            continue;
        };
        // Never learn loopback endpoints (they refer to the client device, not the remote host).
        if is_local_loopback_host(host) {
            continue;
        }
        let origin = url.origin().ascii_serialization();
        if endpoint.kind.as_deref() == Some("tailnet") || is_tailnet_host(host) {
            tailscale_origins.insert(origin.clone());
        }
        reported_urls.insert(origin, url);
    }

    let mut known_origins: HashSet<String> = entry
        .routes
        .iter()
        .filter(|r| !r.is_learned())
        .filter_map(|r| r.http_base_url())
        .map(|u| u.trim_end_matches('/').to_owned())
        .collect();

    let mut next: Vec<ConnectionRoute> = Vec::new();
    for route in &entry.routes {
        if !route.is_learned() {
            next.push(route.clone());
            continue;
        }
        let Some(origin) = route
            .http_base_url()
            .map(|u| u.trim_end_matches('/').to_owned())
        else {
            continue;
        };
        if !reported_urls.contains_key(&origin) || known_origins.contains(&origin) {
            continue;
        }
        let is_ts = tailscale_origins.contains(&origin);
        if sends_token_in_clear(&entry.routes, route, Some(is_ts)) {
            continue;
        }
        known_origins.insert(origin);
        next.push(route.clone());
    }

    for (origin, url) in reported_urls {
        if known_origins.contains(&origin) {
            continue;
        }
        let is_ts = tailscale_origins.contains(&origin);
        if url.scheme() == "http"
            && let Some(cred_id) = shared_credential.as_deref()
            && !is_ts
            && !token_allows_plain_http(&entry.routes, cred_id)
        {
            continue;
        }
        let http_base_url = format!("{origin}/");
        let ws_base_url = http_to_ws_base(&http_base_url);
        let route_id = format!("learned:{}:{origin}", entry.environment_id);
        let learned_route = ConnectionRoute {
            id: route_id.clone(),
            transport: RouteTransport::Bearer {
                connection_id: route_id,
                http_base_url,
                ws_base_url,
                learned: true,
                authorization: authorization.clone(),
                network: if is_ts {
                    Some("tailscale".to_owned())
                } else {
                    None
                },
            },
            credential_route_id: shared_credential.clone(),
        };
        next = insert_route(&next, learned_route, false);
    }

    if next == entry.routes {
        None
    } else {
        Some(next)
    }
}

/// Identity & scope verification result when connecting or switching routes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouteVerificationError {
    EnvironmentMismatch { expected: String, actual: String },
    MissingRequiredScopes { missing: Vec<String> },
    RevokedSession { reason: String },
    InsecureDowngrade { route_id: String },
}

impl std::fmt::Display for RouteVerificationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EnvironmentMismatch { expected, actual } => write!(
                f,
                "Environment identity mismatch: expected {expected}, host reported {actual}"
            ),
            Self::MissingRequiredScopes { missing } => {
                write!(f, "Missing required scopes: {}", missing.join(", "))
            }
            Self::RevokedSession { reason } => write!(f, "Session revoked: {reason}"),
            Self::InsecureDowngrade { route_id } => {
                write!(
                    f,
                    "Refusing insecure plain HTTP downgrade on route {route_id}"
                )
            }
        }
    }
}

/// Checks whether `granted` satisfies `required` (including legacy parent scope aliases).
pub fn has_scope(granted: &[String], required: &str) -> bool {
    if granted.is_empty() {
        return false;
    }
    for scope in granted {
        let s = scope.trim();
        if s == required || s == "*" || s == "owner" || s == "admin" {
            return true;
        }
        // Legacy parent scopes compatibility:
        match required {
            "orchestration:read"
                if matches!(
                    s,
                    "orchestration:operate" | "orchestration:write" | "orchestration:*"
                ) =>
            {
                return true;
            }
            "orchestration:operate" if matches!(s, "orchestration:write" | "orchestration:*") => {
                return true;
            }
            "settings:read"
                if matches!(s, "settings:write" | "settings:*" | "orchestration:operate") =>
            {
                return true;
            }
            "settings:write" if matches!(s, "settings:*" | "orchestration:operate") => {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// Verifies host identity and granted scopes on route establishment or failover.
pub fn verify_route_identity_and_scopes(
    expected_environment_id: Option<&str>,
    reported_environment_id: &str,
    granted_scopes: &[String],
    required_scopes: &[&str],
) -> Result<(), RouteVerificationError> {
    if let Some(expected) = expected_environment_id
        && !expected.is_empty()
        && expected != reported_environment_id
    {
        return Err(RouteVerificationError::EnvironmentMismatch {
            expected: expected.to_owned(),
            actual: reported_environment_id.to_owned(),
        });
    }
    if !required_scopes.is_empty() && !granted_scopes.is_empty() {
        let missing: Vec<String> = required_scopes
            .iter()
            .filter(|req| !has_scope(granted_scopes, req))
            .map(|s| (*s).to_owned())
            .collect();
        if !missing.is_empty() {
            return Err(RouteVerificationError::MissingRequiredScopes { missing });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_classification_and_ranking_matches_baseline() {
        let r_loop = ConnectionRoute::primary("http://127.0.0.1:3773");
        let r_lan = ConnectionRoute::bearer("lan-1", "http://192.168.1.44:3773", None);
        let r_ts = ConnectionRoute::bearer(
            "ts-1",
            "https://mac-studio.tail1234.ts.net",
            Some("tailscale".to_owned()),
        );
        let r_ssh = ConnectionRoute::ssh(
            "ssh-1",
            SshTargetConfig {
                alias: "devbox".to_owned(),
                hostname: "devbox.example.com".to_owned(),
                username: Some("andrey".to_owned()),
                port: Some(22),
                remote_port: Some(3773),
            },
        );
        let r_relay = ConnectionRoute::relay("https://connect.t3.codes", "acct-1", "host-1");

        assert_eq!(r_loop.kind(), RouteKind::Loopback);
        assert_eq!(r_lan.kind(), RouteKind::Lan);
        assert_eq!(r_ts.kind(), RouteKind::Tailnet);
        assert_eq!(r_ssh.kind(), RouteKind::Ssh);
        assert_eq!(r_relay.kind(), RouteKind::Relay);

        let mut routes = Vec::new();
        for r in [r_relay, r_ssh, r_ts, r_lan, r_loop] {
            routes = insert_route(&routes, r, false);
        }
        let kinds: Vec<RouteKind> = routes.iter().map(ConnectionRoute::kind).collect();
        assert_eq!(
            kinds,
            vec![
                RouteKind::Loopback,
                RouteKind::Lan,
                RouteKind::Tailnet,
                RouteKind::Ssh,
                RouteKind::Relay,
            ]
        );
    }

    #[test]
    fn never_learns_loopback_or_downgrades_https_token_to_plain_http() {
        let https_route =
            ConnectionRoute::bearer("https-1", "https://studio.example.com:3773", None);
        let entry = ConnectionCatalogEntry {
            environment_id: "env-1".to_owned(),
            label: "Studio".to_owned(),
            routes: vec![https_route.clone()],
            active_route_id: Some(https_route.id.clone()),
            revoked: false,
            revoked_reason: None,
            granted_scopes: vec![SCOPE_ORCHESTRATION_READ.to_owned()],
            cloud_account_id: None,
            boat: None,
            last_connected_at_ms: None,
        };
        let reported = vec![
            ReportedEndpoint {
                http_base_url: "http://127.0.0.1:3773".to_owned(),
                kind: None,
            },
            ReportedEndpoint {
                http_base_url: "http://192.168.1.50:3773".to_owned(),
                kind: Some("lan".to_owned()),
            },
            ReportedEndpoint {
                http_base_url: "https://studio.tail123.ts.net".to_owned(),
                kind: Some("tailnet".to_owned()),
            },
        ];
        let merged = merge_learned_routes(&entry, &https_route, &reported, true)
            .expect("should learn tailscale HTTPS");
        assert_eq!(merged.len(), 2);
        // Loopback ignored, plain HTTP LAN blocked (HTTPS token cannot downgrade to plain HTTP).
        assert!(merged.iter().all(|r| r.kind() != RouteKind::Loopback));
        assert!(merged.iter().all(|r| r.kind() != RouteKind::Lan));
        assert!(merged.iter().any(|r| r.kind() == RouteKind::Tailnet));
    }

    #[test]
    fn cloud_account_switch_updates_relay_only_and_preserves_direct_hosts() {
        let mut catalog = ConnectionCatalogDocument::default();
        catalog.upsert_direct_environment(
            "env-local",
            "Local Mac",
            ConnectionRoute::primary("http://127.0.0.1:3773"),
            vec![SCOPE_ORCHESTRATION_OPERATE.to_owned()],
        );
        catalog.upsert_direct_environment(
            "env-lan",
            "Office Box",
            ConnectionRoute::bearer("lan-1", "https://192.168.1.20:3773", None),
            vec![SCOPE_ORCHESTRATION_OPERATE.to_owned()],
        );

        // Sign in Account A with a relay-only host and a relay route on Office Box.
        catalog.switch_cloud_account(
            CloudAccountState {
                account_id: Some("acct-a".to_owned()),
                email: Some("alice@example.com".to_owned()),
                display_name: Some("Alice".to_owned()),
                relay_base_url: Some("https://relay.example.com".to_owned()),
            },
            vec![
                RelayHostRegistration {
                    environment_id: "env-cloud-a".to_owned(),
                    label: "Alice Cloud Host".to_owned(),
                    host_id: "host-a".to_owned(),
                    relay_base_url: "https://relay.example.com".to_owned(),
                    direct_endpoints: vec![],
                },
                RelayHostRegistration {
                    environment_id: "env-lan".to_owned(),
                    label: "Office Box".to_owned(),
                    host_id: "host-office".to_owned(),
                    relay_base_url: "https://relay.example.com".to_owned(),
                    direct_endpoints: vec![],
                },
            ],
            false,
        );
        assert!(catalog.get("env-cloud-a").is_some());
        assert!(catalog.get("env-lan").unwrap().has_relay_route());

        // Switch to Account B: env-cloud-a removed, env-cloud-b added, direct routes intact!
        catalog.switch_cloud_account(
            CloudAccountState {
                account_id: Some("acct-b".to_owned()),
                email: Some("bob@example.com".to_owned()),
                display_name: Some("Bob".to_owned()),
                relay_base_url: Some("https://relay.example.com".to_owned()),
            },
            vec![RelayHostRegistration {
                environment_id: "env-cloud-b".to_owned(),
                label: "Bob Cloud Host".to_owned(),
                host_id: "host-b".to_owned(),
                relay_base_url: "https://relay.example.com".to_owned(),
                direct_endpoints: vec![],
            }],
            false,
        );
        assert!(catalog.get("env-local").is_some());
        assert!(catalog.get("env-lan").is_some());
        assert!(catalog.get("env-lan").unwrap().has_direct_route());
        assert!(!catalog.get("env-lan").unwrap().has_relay_route());
        assert!(catalog.get("env-cloud-a").is_none());
        assert!(catalog.get("env-cloud-b").is_some());
    }

    #[test]
    fn verifies_environment_identity_and_legacy_parent_scopes() {
        assert!(
            verify_route_identity_and_scopes(
                Some("env-1"),
                "env-1",
                &["orchestration:write".to_owned()],
                &[SCOPE_ORCHESTRATION_READ, SCOPE_ORCHESTRATION_OPERATE],
            )
            .is_ok()
        );
        assert!(matches!(
            verify_route_identity_and_scopes(Some("env-1"), "env-2", &[], &[]),
            Err(RouteVerificationError::EnvironmentMismatch { .. })
        ));
        assert!(matches!(
            verify_route_identity_and_scopes(
                Some("env-1"),
                "env-1",
                &[SCOPE_ORCHESTRATION_READ.to_owned()],
                &[SCOPE_ORCHESTRATION_OPERATE],
            ),
            Err(RouteVerificationError::MissingRequiredScopes { .. })
        ));
    }
}
