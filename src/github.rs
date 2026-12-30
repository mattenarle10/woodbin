use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{collections::HashSet, path::Path, process::Command};

#[derive(Default)]
pub struct Checks {
    open: HashSet<String>,
    issues: HashSet<u64>,
    merged: HashSet<(String, String)>,
}

fn query(repo: &Path, args: &[&str]) -> Result<Value> {
    let out = crate::child::capture(
        Command::new("gh")
            .current_dir(repo)
            .env("GH_PROMPT_DISABLED", "1")
            .env_remove("GH_REPO")
            .env_remove("GH_HOST")
            .args(args),
        60,
    )?;
    ensure!(out.status.success(), "GitHub request failed");
    Ok(serde_json::from_slice(&out.stdout)?)
}

impl Checks {
    pub fn load(repo: &Path, base: &str, review: bool, branch: Option<&str>) -> Result<Self> {
        let mut checks = Self::default();
        let info = query(repo, &["repo", "view", "--json", "nameWithOwner"])?;
        let slug = info["nameWithOwner"]
            .as_str()
            .context("unknown GitHub repo")?;
        ensure!(
            slug.split('/').count() == 2
                && slug
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_-./".contains(c)),
            "invalid repo name"
        );
        // A fresh check still needs all open PRs (a detached commit may
        // match by tip). Closed PR evidence only matters for the selected ref.
        for endpoint in [
            "issues?state=open&per_page=100",
            if review {
                "pulls?state=open&per_page=100"
            } else {
                "pulls?state=all&per_page=100"
            },
        ] {
            let pages = query(
                repo,
                &[
                    "api",
                    "--method",
                    "GET",
                    "--paginate",
                    "--slurp",
                    &format!("repos/{slug}/{endpoint}"),
                ],
            )?;
            checks.include(&pages, endpoint.starts_with("issues"), base, slug)?;
        }
        if review && let Some(branch) = branch {
            let (owner, _) = slug.split_once('/').context("missing repository owner")?;
            let pages = query(
                repo,
                &[
                    "api",
                    "--method",
                    "GET",
                    "--paginate",
                    "--slurp",
                    &format!("repos/{slug}/pulls"),
                    "-f",
                    "state=closed",
                    "-f",
                    "per_page=100",
                    "-f",
                    &format!("head={owner}:{branch}"),
                    "-f",
                    &format!("base={base}"),
                ],
            )?;
            checks.include(&pages, false, base, slug)?;
        }
        Ok(checks)
    }
    fn include(&mut self, pages: &Value, issues: bool, base: &str, slug: &str) -> Result<()> {
        ensure!(
            pages.as_array().is_some_and(|p| !p.is_empty()),
            "empty GitHub response"
        );
        for page in pages.as_array().context("missing pages")? {
            for item in page.as_array().context("invalid page")? {
                if issues {
                    self.issues
                        .insert(item["number"].as_u64().context("invalid issue")?);
                } else {
                    let name = item["head"]["ref"].as_str().context("invalid PR")?;
                    let sha = item["head"]["sha"].as_str().context("missing PR tip")?;
                    ensure!(
                        !name.is_empty()
                            && !sha.is_empty()
                            && matches!(item["state"].as_str(), Some("open" | "closed")),
                        "invalid pull request"
                    );
                    if item["state"] == "open" {
                        self.open.insert(name.into());
                        self.open.insert(sha.into());
                    } else if item["merged_at"].is_string()
                        && item["base"]["ref"] == base
                        && item["head"]["repo"]["full_name"] == slug
                    {
                        self.merged.insert((name.into(), sha.into()));
                    }
                }
            }
        }
        Ok(())
    }
    pub fn open(&self, name: &str, oid: &str) -> bool {
        self.open.contains(name)
            || self.open.contains(oid)
            || name
                .split(|c: char| !c.is_ascii_digit())
                .filter_map(|s| s.parse::<u64>().ok())
                .any(|n| self.issues.contains(&n))
    }
    pub fn merged(&self, name: &str, oid: &str) -> bool {
        self.merged.contains(&(name.into(), oid.into()))
    }
}

pub fn update() -> Result<()> {
    use std::io::{self, Write};
    let releases = query(
        &std::env::current_dir()?,
        &[
            "api",
            "--hostname",
            "github.com",
            "--method",
            "GET",
            "repos/mattenarle10/woodbin/releases?per_page=100",
        ],
    )
    .context("could not check releases with gh")?;
    let current = semver::Version::parse(env!("CARGO_PKG_VERSION"))?;
    let latest = releases
        .as_array()
        .context("unexpected release list")?
        .iter()
        .filter(|r| r["draft"] == false && r["prerelease"] == false)
        .filter_map(|r| {
            r["tag_name"]
                .as_str()?
                .strip_prefix('v')?
                .parse::<semver::Version>()
                .ok()
        })
        .filter(|v| v.pre.is_empty())
        .max();
    let mut out = io::stdout().lock();
    match latest {
        Some(v) if v > current => writeln!(
            out,
            "Update available  {current} → {v}\nhttps://github.com/mattenarle10/woodbin/releases/tag/v{v}"
        )?,
        Some(_) => writeln!(out, "Woodbin {current} · No newer stable release.")?,
        None => writeln!(out, "Woodbin {current} · No stable release published yet.")?,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn matches_issue_numbers_and_requires_exact_merge_evidence() {
        let mut g = Checks::default();
        g.include(&json!([[{"number":42}]]), true, "main", "a/b")
            .unwrap();
        assert!(g.open("task-42", "other"));
        assert!(!g.open("task-420", "other"));
        let prs = json!([[{"state":"open","head":{"ref":"topic","sha":"active"}}],
          [{"state":"closed","merged_at":"date","head":{"ref":"done","sha":"abc","repo":{"full_name":"a/b"}},"base":{"ref":"main"}}]]);
        g.include(&prs, false, "main", "a/b").unwrap();
        assert!(g.open("topic", "other"));
        assert!(g.open("detached", "active"));
        assert!(g.merged("done", "abc"));
        assert!(!g.merged("done", "xyz"));
        let mut other = Checks::default();
        other.include(&prs, false, "main", "fork/b").unwrap();
        other.include(&prs, false, "other", "a/b").unwrap();
        assert!(!other.merged("done", "abc"));
        assert!(other.include(&json!([]), true, "main", "a/b").is_err());
    }
}
