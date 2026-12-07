// Copyright 2026 omniTerm contributors. SPDX-License-Identifier: Apache-2.0
//! Bounded ROS 2 observations on local/shared SSH hosts; no terminal input.
use crate::remote::manager::{Manager, Remote};
use base64::{Engine, engine::general_purpose::STANDARD};
use omniterm_terminal_host::host::Host;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub setup: Option<String>,
    #[serde(default)]
    pub domain: Option<u32>,
    #[serde(default)]
    pub local_only: Option<bool>,
    #[serde(default = "seconds")]
    pub seconds: u64,
    #[serde(default)]
    pub topic: Option<String>,
    #[serde(default)]
    pub expected_hz: Option<f64>,
}
fn seconds() -> u64 {
    3
}
impl Default for Config {
    fn default() -> Self {
        Self {
            setup: None,
            domain: None,
            local_only: None,
            seconds: 3,
            topic: None,
            expected_hz: None,
        }
    }
}
impl Config {
    fn validate(&self) -> Result<(), String> {
        if !(2..=10).contains(&self.seconds) {
            return Err("Observation window must be 2–10 seconds".into());
        }
        if self.domain.is_some_and(|v| v > 232) {
            return Err("Domain ID must be 0–232".into());
        }
        if self
            .setup
            .as_ref()
            .is_some_and(|v| !v.starts_with('/') || v.len() > 4096 || v.contains('\0'))
        {
            return Err("setup must be an absolute setup.bash path on the selected host".into());
        }
        if self.topic.as_ref().is_some_and(|v| !topic_name(v)) {
            return Err("topic must be an absolute ROS topic name".into());
        }
        if self
            .expected_hz
            .is_some_and(|v| !v.is_finite() || v <= 0.0 || v > 100000.0)
        {
            return Err("expectedHz must be between 0 and 100000".into());
        }
        if self.expected_hz.is_some() && self.topic.is_none() {
            return Err("expectedHz requires a topic".into());
        }
        Ok(())
    }
}
fn topic_name(s: &str) -> bool {
    s.len() <= 512
        && s.starts_with('/')
        && s[1..].split('/').all(|token| {
            !token.is_empty()
                && !token.as_bytes()[0].is_ascii_digit()
                && token
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_')
        })
}
fn double_quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        if matches!(c, '\\' | '"' | '$' | '`') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}
pub fn script(config: &Config) -> Result<String, String> {
    config.validate()?;
    let payload = STANDARD.encode(serde_json::to_vec(config).map_err(|e| e.to_string())?);
    let helper = STANDARD.encode(include_str!("probe.py"));
    let mut inner = String::from("set -e\n");
    if let Some(setup) = &config.setup {
        inner.push_str(&format!(
            "setup=$(printf %s {} | base64 -d)\n",
            STANDARD.encode(setup)
        ));
        inner.push_str("if [ ! -r \"$setup\" ]; then echo setup-file-unreadable; exit 1; fi\nsource \"$setup\"\nexport OMNITERM_ROS_SETUP=\"$setup\"\n");
    } else {
        inner.push_str("if [ -n \"$ROS_DISTRO\" ] && [ -r \"/opt/ros/$ROS_DISTRO/setup.bash\" ]; then\n source \"/opt/ros/$ROS_DISTRO/setup.bash\"\n export OMNITERM_ROS_SETUP=\"/opt/ros/$ROS_DISTRO/setup.bash\"\nelif [ -z \"$ROS_DISTRO\" ]; then\n set -- /opt/ros/*/setup.bash\n if [ \"$#\" -eq 1 ] && [ -r \"$1\" ]; then source \"$1\"; export OMNITERM_ROS_SETUP=\"$1\"; fi\nfi\n");
    }
    if let Some(domain) = config.domain {
        inner.push_str(&format!("export ROS_DOMAIN_ID={domain}\n"));
    }
    if let Some(local_only) = config.local_only {
        inner.push_str(&format!(
            "export ROS_LOCALHOST_ONLY={}\n",
            u8::from(local_only)
        ));
    }
    inner.push_str(&format!(
        "exec python3 -c \"import base64;exec(base64.b64decode(\\\"{helper}\\\"))\" {payload}\n"
    ));
    // Shared SSH wraps this inside sh -c '...'; all user content is base64.
    let command = format!("exec bash --noprofile --norc -c {}", double_quote(&inner));
    debug_assert!(!command.contains('\''));
    Ok(command)
}
pub fn parse(output: &str) -> Result<Value, String> {
    let line = output.lines().rev().find_map(|s| s.strip_prefix("@@omniterm_ros:")).ok_or("ROS 2 probe returned no structured result; check bash/python3, setup script and SSH environment")?;
    if line.len() > 2 * 1024 * 1024 {
        return Err("ROS response exceeds 2 MiB".into());
    }
    let value: Value =
        serde_json::from_str(line).map_err(|e| format!("Invalid ROS result: {e}"))?;
    if value["schemaVersion"] != 1
        || !matches!(value["status"].as_str(), Some("ready" | "unavailable"))
        || !value["topics"].is_array()
        || !value["nodes"].is_array()
    {
        return Err("Unsupported ROS snapshot schema".into());
    }
    Ok(value)
}

struct Job {
    payload: Value,
    at: Instant,
    state: Arc<Mutex<Value>>,
}
pub struct Service {
    host: Arc<Host>,
    remotes: Arc<Manager>,
    jobs: Mutex<HashMap<String, Job>>,
}
impl Service {
    pub fn new(host: Arc<Host>, remotes: Arc<Manager>) -> Arc<Self> {
        Arc::new(Self {
            host,
            remotes,
            jobs: Mutex::default(),
        })
    }
    pub fn hosts(&self) -> Result<Value, String> {
        let list = self.host.handle("workspace.list", json!({}))?;
        let terminals: Vec<_> = list["terminals"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| {
                t["kind"] == "ssh"
                    && t["ref"]["sessionId"]
                        .as_str()
                        .and_then(|id| self.remotes.get(id))
                        .is_some_and(|r| !r.is_independent())
            })
            .map(|t| json!({"ref":t["ref"],"label":t["label"],"kind":t["kind"]}))
            .collect();
        Ok(json!({"local":true,"terminals":terminals}))
    }
    fn remote(&self, p: &Value) -> Result<Option<Arc<Remote>>, String> {
        if p["local"] == true {
            if !p["terminal"].is_null() || !p["epoch"].is_null() {
                return Err("Choose local OR a bound SSH terminal".into());
            }
            if cfg!(windows) {
                return Err("Local ROS probes require a POSIX ROS environment; select a shared Linux SSH host".into());
            }
            return Ok(None);
        }
        let id = p["terminal"]
            .as_str()
            .ok_or("Choose local=true or a terminal/epoch binding")?;
        let epoch = p["epoch"].as_u64().ok_or("epoch is required")?;
        let hosts = self.hosts()?;
        let matches: Vec<_> = hosts["terminals"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| {
                let full = t["ref"]["sessionId"].as_str().unwrap_or("");
                full == id || id.len() >= 8 && full.starts_with(id)
            })
            .collect();
        if matches.len() != 1 || matches[0]["ref"]["epoch"] != epoch {
            return Err(
                "SSH target is missing, ambiguous or reconnected; bind again. Nothing was sent."
                    .into(),
            );
        }
        self.remotes
            .get(matches[0]["ref"]["sessionId"].as_str().unwrap_or(""))
            .map(Some)
            .ok_or("SSH connection closed".into())
    }
    pub fn handle(self: &Arc<Self>, method: &str, p: Value) -> Result<Value, String> {
        if method == "ros.hosts" {
            return self.hosts();
        }
        let id = p["requestId"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 128)
            .ok_or("requestId is required (max 128 bytes)")?
            .to_string();
        if method == "ros.result" {
            return lock(&self.jobs)
                .get(&id)
                .map(|j| lock(&j.state).clone())
                .ok_or("Unknown/expired ROS requestId in this instance".into());
        }
        if !matches!(method, "ros.inspect" | "ros.sample") {
            return Err("Unknown ROS method".into());
        }
        let config: Config = serde_json::from_value(p.get("config").cloned().unwrap_or(json!({})))
            .map_err(|e| e.to_string())?;
        config.validate()?;
        if (method == "ros.sample") != config.topic.is_some() {
            return Err("sample requires a topic; inspect only reads the graph".into());
        }
        let remote = self.remote(&p)?;
        let command = script(&config)?;
        let payload = json!({"method":method,"params":p});
        let mut jobs = lock(&self.jobs);
        if let Some(job) = jobs.get(&id) {
            return if job.payload == payload {
                Ok(lock(&job.state).clone())
            } else {
                Err("requestId already used with different ROS parameters".into())
            };
        }
        if jobs
            .values()
            .filter(|j| lock(&j.state)["operation"]["status"] == "running")
            .count()
            >= 2
        {
            return Err("Two ROS probes already running; wait for their results".into());
        }
        if jobs.len() >= 64
            && let Some(oldest) = jobs
                .iter()
                .filter(|(_, j)| lock(&j.state)["operation"]["status"] != "running")
                .min_by_key(|(_, j)| j.at)
                .map(|(id, _)| id.clone())
        {
            jobs.remove(&oldest);
        }
        let host = remote
            .as_ref()
            .map(|r| r.id().to_string())
            .unwrap_or_else(|| "local".into());
        let state = Arc::new(Mutex::new(
            json!({"requestId":id,"host":host,"operation":{"status":"running"}}),
        ));
        jobs.insert(
            id.clone(),
            Job {
                payload,
                at: Instant::now(),
                state: state.clone(),
            },
        );
        let reply = lock(&state).clone();
        std::thread::spawn(move || {
            let output = if let Some(remote) = remote {
                remote.exec(&command, Duration::from_secs(25))
            } else {
                let mut process = crate::remote::manager::command("sh");
                process.args(["-c", &command]);
                crate::monitor::probe::run_with_timeout(&mut process, Duration::from_secs(25)).ok_or_else(|| "ROS probe failed/timed out; verify readable setup.bash, python3 and ROS libraries".into())
            };
            *lock(&state) = match output.and_then(|out| parse(&out)) {
                Ok(snapshot) => {
                    json!({"requestId":id,"host":host,"operation":{"status":"completed"},"snapshot":snapshot})
                }
                Err(error) => {
                    json!({"requestId":id,"host":host,"operation":{"status":"failed","error":omniterm_terminal_host::redact::redact(&error)}})
                }
            };
        });
        Ok(reply)
    }
    pub fn start_ui(
        self: &Arc<Self>,
        host: Option<&str>,
        config: &Config,
    ) -> Result<String, String> {
        let id = uuid::Uuid::new_v4().to_string();
        let mut p = json!({"requestId":id,"config":config});
        if let Some(host) = host {
            let hosts = self.hosts()?;
            let target = hosts["terminals"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|t| t["ref"]["sessionId"] == host)
                .ok_or("SSH 会话已关闭。")?;
            p["terminal"] = target["ref"]["sessionId"].clone();
            p["epoch"] = target["ref"]["epoch"].clone();
        } else {
            p["local"] = json!(true);
        }
        self.handle(
            if config.topic.is_some() {
                "ros.sample"
            } else {
                "ros.inspect"
            },
            p,
        )?;
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    #[test]
    fn discovery_scope_override_runs_after_setup_and_inherits_when_omitted() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("omni-ros-scope-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let python = dir.join("python3");
        std::fs::write(
            &python,
            "#!/bin/sh\nprintf \"scope=%s\\n\" \"$ROS_LOCALHOST_ONLY\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o700)).unwrap();
        let setup = dir.join("setup.bash");
        std::fs::write(
            &setup,
            format!(
                "export ROS_LOCALHOST_ONLY=0\nexport PATH=\"{}:$PATH\"\n",
                dir.display()
            ),
        )
        .unwrap();
        for (scope, expected) in [
            (None, "scope=0\n"),
            (Some(true), "scope=1\n"),
            (Some(false), "scope=0\n"),
        ] {
            let shell = script(&Config {
                setup: Some(setup.to_string_lossy().into()),
                local_only: scope,
                ..Default::default()
            })
            .unwrap();
            let out = std::process::Command::new("sh")
                .args(["-c", &shell])
                .output()
                .unwrap();
            assert!(out.status.success());
            assert_eq!(String::from_utf8(out.stdout).unwrap(), expected);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
    fn service() -> Arc<Service> {
        let (outbox, _frames) = omniterm_terminal_host::protocol::Outbox::channel();
        Service::new(Host::new(outbox), Arc::new(Manager::new(|| {})))
    }
    #[test]
    fn missing_reconnected_and_mixed_targets_never_dispatch() {
        let service = service();
        for params in [
            json!({"requestId":"a"}),
            json!({"requestId":"b","terminal":"missing","epoch":1}),
            json!({"requestId":"c","local":true,"terminal":"missing","epoch":1}),
        ] {
            assert!(service.handle("ros.inspect", params).is_err());
        }
        assert!(lock(&service.jobs).is_empty());
        assert!(
            service
                .handle("ros.result", json!({"requestId":"unknown"}))
                .is_err()
        );
    }
    #[cfg(unix)]
    #[test]
    fn admission_limit_and_request_conflicts_do_not_spawn_more_probes() {
        let service = service();
        for id in ["one", "two"] {
            lock(&service.jobs).insert(
                id.into(),
                Job {
                    payload: json!({}),
                    at: Instant::now(),
                    state: Arc::new(Mutex::new(json!({"operation":{"status":"running"}}))),
                },
            );
        }
        let error = service
            .handle("ros.inspect", json!({"requestId":"three","local":true}))
            .unwrap_err();
        assert!(error.contains("already running"));
        let error = service
            .handle("ros.inspect", json!({"requestId":"one","local":true}))
            .unwrap_err();
        assert!(error.contains("different"));
        assert_eq!(lock(&service.jobs).len(), 2);
    }
    #[test]
    fn shell_encoding_does_not_evaluate_setup_or_topic_text() {
        let config = Config {
            setup: Some("/tmp/a'b;$(touch BAD)`id`/setup.bash".into()),
            topic: Some("/camera/image".into()),
            ..Default::default()
        };
        let shell = script(&config).unwrap();
        assert!(!shell.contains('\''));
        assert!(!shell.contains("touch BAD"));
        assert!(!shell.contains("/camera/image"));
        for topic in ["/", "/a//b", "/1bad", "/a;id", "relative"] {
            assert!(!topic_name(topic));
        }
        assert!(topic_name("/robot_1/camera/image_raw"));
    }
    #[test]
    fn options_and_structured_output_are_checked() {
        assert!(
            script(&Config {
                seconds: 100,
                ..Default::default()
            })
            .is_err()
        );
        assert!(
            script(&Config {
                domain: Some(233),
                ..Default::default()
            })
            .is_err()
        );
        assert!(parse("warning\n@@omniterm_ros:{\"schemaVersion\":1,\"status\":\"ready\",\"topics\":[],\"nodes\":[]}\n").is_ok());
        assert!(parse("{\"status\":\"ready\"}").is_err());
        assert!(parse("@@omniterm_ros:{\"schemaVersion\":2}").is_err());
    }
    #[cfg(unix)]
    #[test]
    fn encoded_runner_preserves_literal_setup_path() {
        let dir = std::env::temp_dir().join(format!("omni-ros-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let setup = dir.join("a'b $nope `id`.bash");
        std::fs::write(&setup, "printf \"literal-setup-ok\\n\"\nexit 0\n").unwrap();
        let command = script(&Config {
            setup: Some(setup.to_string_lossy().into()),
            ..Default::default()
        })
        .unwrap();
        let out = std::process::Command::new("sh")
            .args(["-c", &command])
            .output()
            .unwrap();
        assert!(out.status.success());
        assert_eq!(String::from_utf8(out.stdout).unwrap(), "literal-setup-ok\n");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
