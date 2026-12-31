use crate::error::{Error, Shared};
use serde::Deserialize;
use std::{
    collections::BTreeSet,
    process::{Command, Stdio},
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

/// Run `gh` and return its stdout, or an error when it fails.
fn gh(args: &[&str], target: &str) -> Result<Vec<u8>, Shared> {
    let out = Command::new("gh")
        .args(args)
        .stderr(Stdio::inherit())
        .output()
        .map_err(|cause| Shared::GhSpawn { target: target.to_string(), cause })?;
    if !out.status.success() {
        return Err(Shared::GhExit { target: target.to_string(), status: out.status });
    }
    Ok(out.stdout)
}

/// Parse gh's JSON rows. Empty output counts as no rows, as jq did.
fn parse_rows<T: serde::de::DeserializeOwned>(out: &[u8]) -> Result<Vec<T>, serde_json::Error> {
    if out.iter().all(u8::is_ascii_whitespace) {
        return Ok(Vec::new());
    }
    serde_json::from_slice(out)
}

/// The position of a parse failure. The text of `gh` output stays out of the error.
fn parse_failed(target: &str, e: serde_json::Error) -> Shared {
    Shared::GhParse { target: target.to_string(), line: e.line(), column: e.column() }
}

/// The open, non-draft pull requests of one target.
pub fn list_candidates(target: &str) -> Result<Vec<Candidate>, Error> {
    let out = if target.contains('/') {
        gh(&["pr", "list", "-R", target, "--state", "open", "--limit", "1000", "--json", "url,isDraft,updatedAt"], target)
    } else {
        gh(&["search", "prs", "--owner", target, "--state", "open", "--draft=false", "--limit", "1000", "--json", "url,updatedAt"], target)
    }?;
    let rows: Vec<CandidateRow> =
        parse_rows(&out).map_err(|e| parse_failed(target, e))?;
    Ok(rows
        .into_iter()
        .filter(|r| !r.is_draft)
        .map(|r| Candidate { url: r.url, updated: r.updated_at })
        .collect())
}

/// The open pull requests of one repository, with their branches.
pub fn list_refs(repo: &str) -> Result<Vec<Ref>, Error> {
    let failed = |error| Error::Refs { repo: repo.to_string(), error };
    let out = gh(&["pr", "list", "-R", repo, "--state", "open", "--limit", "1000", "--json", "url,baseRefName,headRefName,isCrossRepository"], repo)
        .map_err(failed)?;
    let rows: Vec<RefRow> =
        parse_rows(&out).map_err(|e| failed(parse_failed(repo, e)))?;
    Ok(rows
        .into_iter()
        .map(|r| Ref { url: r.url, base: r.base, head: r.head, cross: r.cross })
        .collect())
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
