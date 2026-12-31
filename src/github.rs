use serde::Deserialize;
use std::{
    collections::BTreeSet,
    process::{Command, Output, Stdio},
};

/// An open pull request that the picker may hand out.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub url: String,
    pub updated: String,
}

/// One open pull request's base and head branch, for the stack order.
#[derive(Debug, Clone)]
pub struct Ref {
    pub url: String,
    pub base: String,
    pub head: String,
    pub cross: bool,
}

#[derive(Deserialize)]
struct CandidateRow {
    url: String,
    #[serde(rename = "updatedAt")]
    updated_at: String,
    #[serde(rename = "isDraft", default)]
    is_draft: bool,
}

#[derive(Deserialize)]
struct RefRow {
    url: String,
    #[serde(rename = "baseRefName")]
    base: String,
    #[serde(rename = "headRefName")]
    head: String,
    #[serde(rename = "isCrossRepository", default)]
    cross: bool,
}

/// Run `gh` and return its output, or `None` when it cannot start. The caller checks the status.
fn gh(args: &[&str], stderr: Stdio) -> Option<Output> {
    Command::new("gh").args(args).stderr(stderr).output().ok()
}

/// Parse gh's JSON rows. Empty output counts as no rows, as jq did.
fn parse_rows<T: serde::de::DeserializeOwned>(out: &[u8]) -> Result<Vec<T>, serde_json::Error> {
    if out.iter().all(u8::is_ascii_whitespace) {
        return Ok(Vec::new());
    }
    serde_json::from_slice(out)
}

/// The open, non-draft pull requests of one target.
pub fn list_candidates(target: &str) -> Result<Vec<Candidate>, String> {
    let fail = || format!("pr-pick-rs: gh failed for target {target}");
    let out = if target.contains('/') {
        gh(&["pr", "list", "-R", target, "--state", "open", "--limit", "1000", "--json", "url,isDraft,updatedAt"], Stdio::inherit())
    } else {
        gh(&["search", "prs", "--owner", target, "--state", "open", "--draft=false", "--limit", "1000", "--json", "url,updatedAt"], Stdio::inherit())
    }
    .filter(|o| o.status.success())
    .map(|o| o.stdout)
    .ok_or_else(fail)?;
    let rows: Vec<CandidateRow> = parse_rows(&out).map_err(|_| fail())?;
    Ok(rows
        .into_iter()
        .filter(|r| !r.is_draft)
        .map(|r| Candidate { url: r.url, updated: r.updated_at })
        .collect())
}

/// The open pull requests of one repository, with their branches. Also returns gh's stderr,
/// which the caller prints in repository order.
pub fn list_refs(repo: &str) -> (Vec<u8>, Result<Vec<Ref>, String>) {
    let fail = || format!("pr-pick-rs: gh failed for repo {repo}");
    let out = gh(&["pr", "list", "-R", repo, "--state", "open", "--limit", "1000", "--json", "url,baseRefName,headRefName,isCrossRepository"], Stdio::piped());
    let refs = out
        .as_ref()
        .filter(|o| o.status.success())
        .and_then(|o| parse_rows::<RefRow>(&o.stdout).ok())
        .ok_or_else(fail)
        .map(|rows| rows.into_iter().map(|r| Ref { url: r.url, base: r.base, head: r.head, cross: r.cross }).collect());
    (out.map(|o| o.stderr).unwrap_or_default(), refs)
}

/// The `owner/repo` part of a pull request URL, or `None` for another URL.
pub fn repo_of_pr_url(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://github.com/")?;
    let mut parts = rest.splitn(3, '/');
    let owner = parts.next()?;
    let name = parts.next()?;
    if !parts.next()?.starts_with("pull/") {
        return None;
    }
    Some(&rest[..owner.len() + 1 + name.len()])
}

/// Every repository that the candidates belong to, sorted.
pub fn repos_of(candidates: &[Candidate]) -> BTreeSet<String> {
    candidates
        .iter()
        .filter_map(|c| repo_of_pr_url(&c.url))
        .map(str::to_string)
        .collect()
}
