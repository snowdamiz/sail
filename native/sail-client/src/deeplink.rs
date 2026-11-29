//! Deep links (`sail://`, `t3code://`), hosted web URLs, pairing links, and CLI activation parser.
//!
//! Credentials/tokens embedded in query or fragment parameters are parsed once and immediately
//! scrubbed from any logged or displayed representation.

use url::Url;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeepLinkAction {
    OpenThread {
        environment_id: Option<String>,
        thread_id: String,
        prompt: Option<String>,
        draft: Option<String>,
        caret: Option<usize>,
    },
    NewThread {
        project_id: Option<String>,
        repo: Option<String>,
        prompt: Option<String>,
    },
    OpenProject {
        project_id: String,
    },
    OpenWorkspace {
        path: String,
    },
    OpenSettings {
        section: String,
    },
    OpenBoats {
        machine_id: Option<String>,
    },
    PairHost {
        host_url: String,
        label: Option<String>,
        credential: Option<String>,
        environment_id: Option<String>,
    },
}

/// Parses a `sail://`, `t3code://`, or `http(s)://` deep link URL into a typed navigation action.
pub fn parse_deep_link(raw: &str) -> Option<DeepLinkAction> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let url = Url::parse(trimmed).ok()?;
    let scheme = url.scheme().to_ascii_lowercase();
    match scheme.as_str() {
        "sail" | "t3code" => parse_custom_scheme(&url),
        "http" | "https" => parse_web_url(&url),
        _ => None,
    }
}

fn query_param(url: &Url, key: &str) -> Option<String> {
    url.query_pairs()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
        .filter(|v| !v.is_empty())
}

fn fragment_param(url: &Url, key: &str) -> Option<String> {
    let frag = url.fragment()?;
    let cleaned = frag.strip_prefix('#').unwrap_or(frag);
    for pair in cleaned.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && k == key
            && !v.is_empty()
        {
            return Some(percent_decode_simple(v));
        }
    }
    None
}

fn percent_decode_simple(raw: &str) -> String {
    url::form_urlencoded::parse(format!("v={raw}").as_bytes())
        .next()
        .map(|(_, v)| v.into_owned())
        .unwrap_or_else(|| raw.to_owned())
}

fn parse_custom_scheme(url: &Url) -> Option<DeepLinkAction> {
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    let segments: Vec<&str> = url
        .path_segments()
        .map(|s| s.filter(|seg| !seg.is_empty()).collect())
        .unwrap_or_default();

    match host.as_str() {
        "threads" | "thread" => {
            let (environment_id, thread_id) = match segments.as_slice() {
                [env_id, thread_id, ..] => (Some((*env_id).to_owned()), (*thread_id).to_owned()),
                [thread_id] => (query_param(url, "environment"), (*thread_id).to_owned()),
                [] => {
                    let thread_id = query_param(url, "thread")?;
                    (query_param(url, "environment"), thread_id)
                }
            };
            Some(DeepLinkAction::OpenThread {
                environment_id,
                thread_id,
                prompt: query_param(url, "prompt"),
                draft: query_param(url, "draft"),
                caret: query_param(url, "caret").and_then(|v| v.parse().ok()),
            })
        }
        "new" => Some(DeepLinkAction::NewThread {
            project_id: query_param(url, "projectId").or_else(|| query_param(url, "project")),
            repo: query_param(url, "repo").or_else(|| query_param(url, "cwd")),
            prompt: query_param(url, "prompt"),
        }),
        "projects" | "project" => {
            let project_id = segments
                .first()
                .map(|s| (*s).to_owned())
                .or_else(|| query_param(url, "projectId"))?;
            Some(DeepLinkAction::OpenProject { project_id })
        }
        "open" | "workspace" => {
            let path = query_param(url, "path")
                .or_else(|| query_param(url, "cwd"))
                .or_else(|| {
                    let p = url.path();
                    (!p.is_empty() && p != "/").then(|| p.to_owned())
                })?;
            Some(DeepLinkAction::OpenWorkspace { path })
        }
        "settings" => {
            let section = segments.first().copied().unwrap_or("general").to_owned();
            Some(DeepLinkAction::OpenSettings { section })
        }
        "boats" | "boat" => Some(DeepLinkAction::OpenBoats {
            machine_id: segments.first().map(|s| (*s).to_owned()),
        }),
        "pair" => {
            if let Some(nested) = query_param(url, "pairingUrl").or_else(|| query_param(url, "url"))
                && let Some(action) = parse_deep_link(&nested)
            {
                return Some(action);
            }
            let host_url = query_param(url, "host").or_else(|| query_param(url, "server"))?;
            let credential = fragment_param(url, "token")
                .or_else(|| fragment_param(url, "credential"))
                .or_else(|| query_param(url, "token"))
                .or_else(|| query_param(url, "credential"));
            Some(DeepLinkAction::PairHost {
                host_url,
                label: query_param(url, "label"),
                credential,
                environment_id: query_param(url, "environment"),
            })
        }
        _ => None,
    }
}

fn parse_web_url(url: &Url) -> Option<DeepLinkAction> {
    let segments: Vec<&str> = url
        .path_segments()
        .map(|s| s.filter(|seg| !seg.is_empty()).collect())
        .unwrap_or_default();

    // Strip optional leading `/gpui` prefix used by the hosted GPUI route.
    let segs = if segments.first().copied() == Some("gpui") {
        &segments[1..]
    } else {
        &segments[..]
    };

    if segs.is_empty() {
        if let Some(thread_id) = query_param(url, "thread") {
            return Some(DeepLinkAction::OpenThread {
                environment_id: query_param(url, "environment"),
                thread_id,
                prompt: query_param(url, "prompt"),
                draft: query_param(url, "draft"),
                caret: query_param(url, "caret").and_then(|v| v.parse().ok()),
            });
        }
        if let Some(section) = query_param(url, "settings") {
            return Some(DeepLinkAction::OpenSettings { section });
        }
        return None;
    }

    match segs {
        ["pair"] => {
            let host_url = query_param(url, "host")
                .or_else(|| query_param(url, "server"))
                .unwrap_or_else(|| url.origin().ascii_serialization());
            let credential = fragment_param(url, "token")
                .or_else(|| fragment_param(url, "credential"))
                .or_else(|| query_param(url, "token"))
                .or_else(|| query_param(url, "credential"));
            Some(DeepLinkAction::PairHost {
                host_url,
                label: query_param(url, "label"),
                credential,
                environment_id: query_param(url, "environment"),
            })
        }
        ["settings"] => Some(DeepLinkAction::OpenSettings {
            section: "general".to_owned(),
        }),
        ["settings", section, ..] => Some(DeepLinkAction::OpenSettings {
            section: (*section).to_owned(),
        }),
        ["boats"] => Some(DeepLinkAction::OpenBoats { machine_id: None }),
        ["boats", machine_id, ..] => Some(DeepLinkAction::OpenBoats {
            machine_id: Some((*machine_id).to_owned()),
        }),
        ["projects", project_id, ..] => Some(DeepLinkAction::OpenProject {
            project_id: (*project_id).to_owned(),
        }),
        ["threads", thread_id] => Some(DeepLinkAction::OpenThread {
            environment_id: query_param(url, "environment"),
            thread_id: (*thread_id).to_owned(),
            prompt: query_param(url, "prompt"),
            draft: query_param(url, "draft"),
            caret: query_param(url, "caret").and_then(|v| v.parse().ok()),
        }),
        ["threads", env_id, thread_id, ..] => Some(DeepLinkAction::OpenThread {
            environment_id: Some((*env_id).to_owned()),
            thread_id: (*thread_id).to_owned(),
            prompt: query_param(url, "prompt"),
            draft: query_param(url, "draft"),
            caret: query_param(url, "caret").and_then(|v| v.parse().ok()),
        }),
        [env_id, thread_id]
            if !matches!(
                *env_id,
                "api" | "oauth" | "assets" | "ws" | "static" | "usage"
            ) =>
        {
            Some(DeepLinkAction::OpenThread {
                environment_id: Some((*env_id).to_owned()),
                thread_id: (*thread_id).to_owned(),
                prompt: query_param(url, "prompt"),
                draft: query_param(url, "draft"),
                caret: query_param(url, "caret").and_then(|v| v.parse().ok()),
            })
        }
        _ => None,
    }
}

/// Removes `token` and `credential` query/fragment values so URLs are safe to display or store.
pub fn scrub_sensitive_url_params(raw: &str) -> String {
    let Ok(mut url) = Url::parse(raw) else {
        return raw.to_owned();
    };
    let safe_query: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(k, _)| !matches!(k.as_ref(), "token" | "credential" | "code" | "password"))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    if safe_query.is_empty() {
        url.set_query(None);
    } else {
        let mut pairs = url.query_pairs_mut();
        pairs.clear();
        for (k, v) in safe_query {
            pairs.append_pair(&k, &v);
        }
    }
    if let Some(frag) = url.fragment()
        && (frag.contains("token=") || frag.contains("credential="))
    {
        url.set_fragment(None);
    }
    url.into()
}

/// Builds a canonical shareable thread URL matching Sail's copy-thread-link format.
pub fn build_thread_deep_link(
    base_url: Option<&str>,
    environment_id: &str,
    thread_id: &str,
) -> String {
    if let Some(base) = base_url.filter(|s| !s.is_empty()) {
        let trimmed = base.trim_end_matches('/');
        format!("{trimmed}/{environment_id}/{thread_id}")
    } else {
        format!("sail://threads/{environment_id}/{thread_id}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sail_and_t3code_thread_deep_links() {
        let action =
            parse_deep_link("sail://threads/env-alpha/thread-42?draft=Inspect+logs&caret=7")
                .expect("parse thread link");
        assert_eq!(
            action,
            DeepLinkAction::OpenThread {
                environment_id: Some("env-alpha".to_owned()),
                thread_id: "thread-42".to_owned(),
                prompt: None,
                draft: Some("Inspect logs".to_owned()),
                caret: Some(7),
            }
        );

        let legacy = parse_deep_link("t3code://settings/keybindings").expect("parse legacy scheme");
        assert_eq!(
            legacy,
            DeepLinkAction::OpenSettings {
                section: "keybindings".to_owned(),
            }
        );
    }

    #[test]
    fn parses_hosted_pairing_url_and_scrubs_token() {
        let raw = "https://sail.example.com/pair?host=https%3A%2F%2F192.168.1.5%3A3773&label=Studio#token=secret-123";
        let action = parse_deep_link(raw).expect("parse pairing url");
        assert_eq!(
            action,
            DeepLinkAction::PairHost {
                host_url: "https://192.168.1.5:3773".to_owned(),
                label: Some("Studio".to_owned()),
                credential: Some("secret-123".to_owned()),
                environment_id: None,
            }
        );
        let scrubbed = scrub_sensitive_url_params(raw);
        assert!(!scrubbed.contains("secret-123"));
        assert!(!scrubbed.contains("token="));
    }

    #[test]
    fn parses_copied_web_thread_url() {
        let action = parse_deep_link("http://127.0.0.1:3773/env-local/thread-99").unwrap();
        assert_eq!(
            action,
            DeepLinkAction::OpenThread {
                environment_id: Some("env-local".to_owned()),
                thread_id: "thread-99".to_owned(),
                prompt: None,
                draft: None,
                caret: None,
            }
        );
    }
}
