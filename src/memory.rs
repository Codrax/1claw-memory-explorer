// Small helpers around memory entries: pretty JSON, ttl text, and the
// export file + import plan used by both the app and the CLI.

use crate::api::Entry;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// pretty-print if the value is JSON, otherwise None
pub fn pretty(v: &str) -> Option<String> {
    let t = v.trim_start();
    if !(t.starts_with('{') || t.starts_with('[')) {
        return None;
    }
    serde_json::from_str::<serde_json::Value>(v).ok().and_then(|j| serde_json::to_string_pretty(&j).ok())
}

/// one line, max n chars, for tables
pub fn preview(v: &str, n: usize) -> String {
    let one: String = v.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > n { format!("{}...", one.chars().take(n).collect::<String>()) } else { one }
}

pub fn size(v: &str) -> String {
    let b = v.len();
    if b >= 1024 { format!("{:.1} KB", b as f64 / 1024.0) } else { format!("{b} B") }
}

/// "expires in 3 h", "expired", or None when it never expires
pub fn ttl(e: &Entry, now: DateTime<Utc>) -> Option<String> {
    let t = DateTime::parse_from_rfc3339(e.ttl_expires_at.as_deref()?).ok()?;
    let s = (t.with_timezone(&Utc) - now).num_seconds();
    Some(match s {
        s if s <= 0 => "expired".into(),
        s if s < 3600 => format!("expires in {} min", s / 60 + 1),
        s if s < 86400 * 2 => format!("expires in {} h", s / 3600),
        s => format!("expires in {} days", s / 86400),
    })
}

pub fn ago(ts: &str, now: DateTime<Utc>) -> String {
    let Ok(t) = DateTime::parse_from_rfc3339(ts) else { return ts.to_string() };
    let s = (now - t.with_timezone(&Utc)).num_seconds().max(0);
    match s {
        s if s < 60 => "just now".into(),
        s if s < 3600 => format!("{} min ago", s / 60),
        s if s < 86400 => format!("{} h ago", s / 3600),
        s => format!("{} days ago", s / 86400),
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ExportEntry {
    pub key: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_expires_at: Option<String>,
}

/// what `export` writes and `import` reads
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Export {
    pub agent: String,
    pub namespace: String,
    pub exported_at: String,
    pub entries: Vec<ExportEntry>,
}

pub fn export(agent: &str, ns: &str, entries: &[Entry]) -> Export {
    let mut e: Vec<ExportEntry> = entries.iter().map(|x| ExportEntry { key: x.key.clone(), value: x.value.clone(), ttl_expires_at: x.ttl_expires_at.clone() }).collect();
    e.sort_by(|a, b| a.key.cmp(&b.key));
    Export { agent: agent.into(), namespace: ns.into(), exported_at: Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true), entries: e }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Add,
    Update,
    Same,
    /// ttl already passed, writing it back would bring stale memory back
    Expired,
}

/// what an import would do to the live namespace, plus the ttl to send
pub fn plan(file: &Export, live: &[Entry], now: DateTime<Utc>) -> Vec<(ExportEntry, Change, Option<i64>)> {
    file.entries
        .iter()
        .map(|e| {
            let ttl = e.ttl_expires_at.as_deref().and_then(|t| DateTime::parse_from_rfc3339(t).ok()).map(|t| (t.with_timezone(&Utc) - now).num_seconds());
            let c = match (ttl, live.iter().find(|l| l.key == e.key)) {
                (Some(s), _) if s <= 0 => Change::Expired,
                (_, None) => Change::Add,
                (_, Some(l)) if l.value == e.value => Change::Same,
                _ => Change::Update,
            };
            (e.clone(), c, ttl.filter(|s| *s > 0))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(k: &str, v: &str, ttl: Option<&str>) -> Entry {
        Entry { key: k.into(), value: v.into(), ttl_expires_at: ttl.map(String::from), ..Default::default() }
    }

    #[test]
    fn json_and_preview() {
        assert_eq!(pretty("{\"a\":1}").unwrap(), "{\n  \"a\": 1\n}");
        assert!(pretty("hello").is_none());
        assert!(pretty("{broken").is_none());
        assert_eq!(preview("a  b\n c", 10), "a b c");
        assert_eq!(preview("abcdefghijkl", 5), "abcde...");
        assert_eq!(size(&"x".repeat(2048)), "2.0 KB");
    }

    #[test]
    fn ttls() {
        let now = Utc::now();
        let f = |d: chrono::Duration| (now + d).to_rfc3339();
        assert_eq!(ttl(&entry("k", "v", Some(&f(chrono::Duration::hours(3) + chrono::Duration::seconds(30)))), now).as_deref(), Some("expires in 3 h"));
        assert_eq!(ttl(&entry("k", "v", Some(&f(-chrono::Duration::hours(1)))), now).as_deref(), Some("expired"));
        assert_eq!(ttl(&entry("k", "v", None), now), None);
    }

    #[test]
    fn import_plan() {
        let now = Utc::now();
        let live = vec![entry("same", "1", None), entry("changed", "old", None)];
        let src = vec![entry("same", "1", None), entry("changed", "new", None), entry("new", "x", Some(&(now + chrono::Duration::hours(1)).to_rfc3339())), entry("stale", "y", Some(&(now - chrono::Duration::hours(1)).to_rfc3339()))];
        let ex = export("support-bot", "prefs", &src);
        assert_eq!(ex.entries[0].key, "changed"); // sorted
        let p = plan(&ex, &live, now);
        let get = |k: &str| p.iter().find(|x| x.0.key == k).unwrap();
        assert_eq!(get("same").1, Change::Same);
        assert_eq!(get("changed").1, Change::Update);
        assert_eq!(get("new").1, Change::Add);
        assert!(get("new").2.is_some_and(|s| s > 3500));
        assert_eq!(get("stale").1, Change::Expired);
        // round trip through json
        let back: Export = serde_json::from_str(&serde_json::to_string(&ex).unwrap()).unwrap();
        assert_eq!(back.entries, ex.entries);
    }
}
