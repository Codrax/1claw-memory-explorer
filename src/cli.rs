// Headless commands. AGENT can be the agent's name or id.

use crate::api::{Agent, Client, Credentials, KeyKind};
use crate::config::Settings;
use crate::memory::{self, Change};
use std::io::Read;

const HELP: &str = "memory-explorer: look inside your 1Claw agents' memory

usage:
  memory-explorer                              open the app
  memory-explorer agents
  memory-explorer ns AGENT                     list namespaces
  memory-explorer ls AGENT NS                  list entries
  memory-explorer get AGENT NS KEY             print a value
  memory-explorer put AGENT NS KEY [VALUE|-] [--ttl SECS]   (- or nothing reads stdin)
  memory-explorer rm AGENT NS KEY
  memory-explorer search AGENT NS \"query\" [-k 5]
  memory-explorer export AGENT NS [-o FILE]    json backup of a namespace
  memory-explorer import AGENT NS FILE [--dry-run]

Uses ONECLAW_API_KEY or the key saved with 'remember me'.";

fn flag(a: &[String], n: &str) -> Option<String> {
    a.iter().position(|x| x == n).and_then(|i| a.get(i + 1).cloned())
}

/// positional args, skipping flags and their values
fn pos(a: &[String]) -> Vec<String> {
    let mut out = vec![];
    let mut skip = false;
    for x in a {
        if skip {
            skip = false;
        } else if matches!(x.as_str(), "--ttl" | "-k" | "-o") {
            skip = true;
        } else if x != "--dry-run" {
            out.push(x.clone());
        }
    }
    out
}

fn client(s: &Settings) -> Result<Client, String> {
    let key = std::env::var("ONECLAW_API_KEY").ok().filter(|k| !k.trim().is_empty()).or_else(|| (!s.api_key.is_empty()).then(|| s.api_key.clone())).ok_or("no api key: set ONECLAW_API_KEY or use 'remember me' in the app")?;
    let mut c = Client::new(Credentials {
        base_url: std::env::var("ONECLAW_BASE_URL").unwrap_or_else(|_| s.base_url.clone()),
        kind: if key.starts_with("ocv_") { KeyKind::Agent } else { KeyKind::User },
        api_key: key.trim().to_string(),
    });
    c.login()?;
    Ok(c)
}

pub fn find_agent(agents: &[Agent], q: &str) -> Option<Agent> {
    agents.iter().find(|a| a.id == q || a.name == q).or_else(|| agents.iter().find(|a| a.id.starts_with(q))).cloned()
}

pub fn run(args: &[String]) -> Option<i32> {
    let cmd = args.get(1)?.as_str();
    if matches!(cmd, "-h" | "--help" | "help") {
        println!("{HELP}");
        return Some(0);
    }
    if !matches!(cmd, "agents" | "ns" | "ls" | "get" | "put" | "rm" | "search" | "export" | "import") {
        return None;
    }
    let rest = &args[2..];
    let p = pos(rest);
    let r = (|| -> Result<i32, String> {
        let mut c = client(&Settings::load())?;
        let agents = c.agents()?;
        if cmd == "agents" {
            for a in &agents {
                println!("{:<24} {}{}", a.name, a.id, if a.is_active { "" } else { "  (disabled)" });
            }
            return Ok(0);
        }
        let a = p.first().and_then(|q| find_agent(&agents, q)).ok_or("unknown agent (name or id)")?;
        let arg = |i: usize, what: &str| p.get(i).cloned().ok_or(format!("missing {what}"));
        match cmd {
            "ns" => {
                for n in c.namespaces(&a.id)? {
                    println!("{n}");
                }
            }
            "ls" => {
                let now = chrono::Utc::now();
                for e in c.entries(&a.id, &arg(1, "NS")?)? {
                    println!("{:<28} {:>8}  {:<16} {}", e.key, memory::size(&e.value), memory::ttl(&e, now).unwrap_or_default(), memory::preview(&e.value, 60));
                }
            }
            "get" => println!("{}", c.entry(&a.id, &arg(1, "NS")?, &arg(2, "KEY")?)?.value),
            "put" => {
                let v = match p.get(3).map(String::as_str) {
                    Some("-") | None => {
                        let mut s = String::new();
                        std::io::stdin().read_to_string(&mut s).map_err(|e| e.to_string())?;
                        s.strip_suffix('\n').unwrap_or(&s).to_string()
                    }
                    Some(v) => v.to_string(),
                };
                let ttl = flag(rest, "--ttl").map(|t| t.parse::<i64>().map_err(|_| "--ttl is seconds")).transpose()?;
                c.put(&a.id, &arg(1, "NS")?, &arg(2, "KEY")?, &v, ttl)?;
            }
            "rm" => c.delete(&a.id, &arg(1, "NS")?, &arg(2, "KEY")?)?,
            "search" => {
                let k = flag(rest, "-k").and_then(|k| k.parse().ok()).unwrap_or(5);
                for h in c.search(&a.id, &arg(1, "NS")?, &arg(2, "query")?, k)? {
                    println!("{:.3}  {:<28} {}", h.score, h.key, memory::preview(&h.value, 70));
                }
            }
            "export" => {
                let ns = arg(1, "NS")?;
                let ex = memory::export(&a.name, &ns, &c.entries(&a.id, &ns)?);
                let json = serde_json::to_string_pretty(&ex).unwrap_or_default();
                match flag(rest, "-o") {
                    Some(f) => {
                        std::fs::write(&f, json).map_err(|e| e.to_string())?;
                        eprintln!("{} entries -> {f}", ex.entries.len());
                    }
                    None => println!("{json}"),
                }
            }
            _ => {
                let ns = arg(1, "NS")?;
                let file: memory::Export = serde_json::from_str(&std::fs::read_to_string(arg(2, "FILE")?).map_err(|e| e.to_string())?).map_err(|e| format!("not an export file: {e}"))?;
                let plan = memory::plan(&file, &c.entries(&a.id, &ns)?, chrono::Utc::now());
                let dry = rest.iter().any(|x| x == "--dry-run");
                let mut n = 0;
                for (e, ch, ttl) in &plan {
                    let tag = match ch {
                        Change::Add => "+ add",
                        Change::Update => "~ update",
                        Change::Same => "  same",
                        Change::Expired => "  skip (expired)",
                    };
                    println!("{tag:<16} {}", e.key);
                    if matches!(ch, Change::Add | Change::Update) {
                        n += 1;
                        if !dry {
                            c.put(&a.id, &ns, &e.key, &e.value, *ttl)?;
                        }
                    }
                }
                eprintln!("{} {n} entries", if dry { "dry run, would write" } else { "wrote" });
            }
        }
        Ok(0)
    })();
    Some(r.unwrap_or_else(|e| {
        eprintln!("memory-explorer: {e}");
        2
    }))
}
