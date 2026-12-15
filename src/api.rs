// Blocking client for 1Claw agent memory: namespaces, entries, semantic
// search and shared namespaces.
#![allow(dead_code)]

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

pub const DEFAULT_BASE_URL: &str = "https://api.1claw.co";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum KeyKind {
    User,
    Agent,
}

#[derive(Clone, Debug)]
pub struct Credentials {
    pub base_url: String,
    pub kind: KeyKind,
    pub api_key: String,
}

#[derive(Deserialize, Debug, Clone)]
struct TokenResponse {
    access_token: String,
    expires_in: Option<u64>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Agent {
    pub id: String,
    pub name: String,
    pub is_active: bool,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct Entry {
    pub id: String,
    pub agent_id: String,
    pub namespace: String,
    pub key: String,
    pub value: String,
    pub created_at: String,
    pub updated_at: String,
    pub ttl_expires_at: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Hit {
    pub key: String,
    pub value: String,
    pub score: f64,
    pub namespace: String,
}

/// shape isn't in the spec, so parsed loosely
#[derive(Deserialize, Serialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Shared {
    pub id: String,
    #[serde(alias = "name")]
    pub namespace: String,
    pub agent_ids: Vec<String>,
    pub created_at: String,
}

pub struct Client {
    http: reqwest::blocking::Client,
    creds: Credentials,
    token: Option<(String, Instant)>,
}

fn http() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(concat!("memory-explorer/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("http client")
}

impl Client {
    pub fn new(creds: Credentials) -> Self {
        Self { http: http(), creds, token: None }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.creds.base_url.trim_end_matches('/'), path)
    }

    pub fn login(&mut self) -> Result<(), String> {
        let endpoint = match self.creds.kind {
            KeyKind::User => "/v1/auth/api-key-token",
            KeyKind::Agent => "/v1/auth/agent-token",
        };
        let resp = self
            .http
            .post(self.url(endpoint))
            .json(&json!({ "api_key": self.creds.api_key }))
            .send()
            .map_err(|e| format!("network error: {e}"))?;
        let tok: TokenResponse = read_json(resp)?;
        let ttl = tok.expires_in.unwrap_or(900).saturating_sub(30).max(30);
        self.token = Some((tok.access_token, Instant::now() + Duration::from_secs(ttl)));
        Ok(())
    }

    fn bearer(&mut self) -> Result<String, String> {
        match &self.token {
            Some((t, exp)) if Instant::now() < *exp => Ok(t.clone()),
            _ => {
                self.login()?;
                Ok(self.token.as_ref().unwrap().0.clone())
            }
        }
    }

    fn send(&mut self, method: reqwest::Method, path: &str, body: Option<&Value>) -> Result<reqwest::blocking::Response, String> {
        for attempt in 0..2 {
            let token = self.bearer()?;
            let mut req = self.http.request(method.clone(), self.url(path)).bearer_auth(token);
            if let Some(b) = body {
                req = req.json(b);
            }
            let resp = req.send().map_err(|e| format!("network error: {e}"))?;
            if resp.status() == reqwest::StatusCode::UNAUTHORIZED && attempt == 0 {
                self.token = None;
                continue;
            }
            return Ok(resp);
        }
        unreachable!()
    }

    fn get<T: for<'de> Deserialize<'de>>(&mut self, path: &str) -> Result<T, String> {
        let r = self.send(reqwest::Method::GET, path, None)?;
        read_json(r)
    }

    pub fn agents(&mut self) -> Result<Vec<Agent>, String> {
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            agents: Vec<Agent>,
        }
        Ok(self.get::<R>("/v1/agents")?.agents)
    }

    pub fn namespaces(&mut self, agent: &str) -> Result<Vec<String>, String> {
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            namespaces: Vec<String>,
        }
        Ok(self.get::<R>(&format!("/v1/agents/{}/memory", enc(agent)))?.namespaces)
    }

    pub fn entries(&mut self, agent: &str, ns: &str) -> Result<Vec<Entry>, String> {
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            entries: Vec<Entry>,
        }
        Ok(self.get::<R>(&format!("/v1/agents/{}/memory/{}", enc(agent), enc(ns)))?.entries)
    }

    pub fn entry(&mut self, agent: &str, ns: &str, key: &str) -> Result<Entry, String> {
        self.get(&format!("/v1/agents/{}/memory/{}/{}", enc(agent), enc(ns), enc(key)))
    }

    pub fn put(&mut self, agent: &str, ns: &str, key: &str, value: &str, ttl_seconds: Option<i64>) -> Result<Entry, String> {
        let body = json!({ "value": value, "ttl_seconds": ttl_seconds });
        let r = self.send(reqwest::Method::PUT, &format!("/v1/agents/{}/memory/{}/{}", enc(agent), enc(ns), enc(key)), Some(&body))?;
        read_json(r)
    }

    pub fn delete(&mut self, agent: &str, ns: &str, key: &str) -> Result<(), String> {
        let r = self.send(reqwest::Method::DELETE, &format!("/v1/agents/{}/memory/{}/{}", enc(agent), enc(ns), enc(key)), None)?;
        check(r).map(|_| ())
    }

    /// drops the namespace and every entry in it, no undo
    pub fn delete_namespace(&mut self, agent: &str, ns: &str) -> Result<(), String> {
        let r = self.send(reqwest::Method::DELETE, &format!("/v1/agents/{}/memory/{}", enc(agent), enc(ns)), None)?;
        check(r).map(|_| ())
    }

    pub fn search(&mut self, agent: &str, ns: &str, query: &str, top_k: i64) -> Result<Vec<Hit>, String> {
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            results: Vec<Hit>,
        }
        let body = json!({ "namespace": ns, "query": query, "top_k": top_k });
        let r = self.send(reqwest::Method::POST, &format!("/v1/agents/{}/memory/search", enc(agent)), Some(&body))?;
        Ok(read_json::<R>(r)?.results)
    }

    pub fn shared(&mut self) -> Result<Vec<Shared>, String> {
        let v: Value = self.get("/v1/memory/shared-namespaces")?;
        let list = if v.is_array() { v } else { ["shared_namespaces", "namespaces", "items", "data"].iter().find_map(|k| v.get(*k).cloned()).unwrap_or(Value::Array(vec![])) };
        serde_json::from_value(list).map_err(|e| format!("bad response: {e}"))
    }

    pub fn create_shared(&mut self, ns: &str, agent_ids: &[String]) -> Result<(), String> {
        let r = self.send(reqwest::Method::POST, "/v1/memory/shared-namespaces", Some(&json!({ "namespace": ns, "agent_ids": agent_ids })))?;
        check(r).map(|_| ())
    }

    pub fn update_shared(&mut self, id: &str, agent_ids: &[String]) -> Result<(), String> {
        let r = self.send(reqwest::Method::PATCH, &format!("/v1/memory/shared-namespaces/{}", enc(id)), Some(&json!({ "agent_ids": agent_ids })))?;
        check(r).map(|_| ())
    }

    pub fn delete_shared(&mut self, id: &str) -> Result<(), String> {
        let r = self.send(reqwest::Method::DELETE, &format!("/v1/memory/shared-namespaces/{}", enc(id)), None)?;
        check(r).map(|_| ())
    }
}

fn enc(s: &str) -> String {
    urlencoding::encode(s).into_owned()
}

fn enc_path(p: &str) -> String {
    p.split('/').map(enc).collect::<Vec<_>>().join("/")
}

fn check(resp: reqwest::blocking::Response) -> Result<reqwest::blocking::Response, String> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let text = resp.text().unwrap_or_default();
    let msg = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| {
            ["detail", "title", "error", "message"]
                .iter()
                .find_map(|k| v.get(*k).and_then(|m| m.as_str().map(str::to_string)))
        })
        .unwrap_or_else(|| text.chars().take(200).collect());
    Err(format!("{} {}", status.as_u16(), msg).trim().to_string())
}

fn read_json<T: for<'de> Deserialize<'de>>(resp: reqwest::blocking::Response) -> Result<T, String> {
    check(resp)?.json::<T>().map_err(|e| format!("bad response: {e}"))
}
