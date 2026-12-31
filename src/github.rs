use crate::error::{one_line, Error};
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

/// Run `gh` for one target and return its stdout.
fn gh(target: &str, args: &[&str]) -> Result<Vec<u8>, Error> {
    let out = Command::new("gh")
        .args(args)
        .stderr(Stdio::piped())
        .output()
        .map_err(|source| Error::GhSpawn { target: target.into(), source })?;
    if !out.status.success() {
        let mut stderr = one_line(&out.stderr);
        if stderr.is_empty() {
            stderr = "no output on stderr".into();
        }
        return Err(Error::GhFailed { target: target.into(), status: out.status, stderr });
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

/// The open, non-draft pull requests of one target.
pub fn list_candidates(target: &str) -> Result<Vec<Candidate>, Error> {
    let out = if target.contains('/') {
        gh(target, &["pr", "list", "-R", target, "--state", "open", "--limit", "1000", "--json", "url,isDraft,updatedAt"])
    } else {
        gh(target, &["search", "prs", "--owner", target, "--state", "open", "--draft=false", "--limit", "1000", "--json", "url,updatedAt"])
    }?;
    let rows: Vec<CandidateRow> = parse_rows(&out).map_err(|source| Error::GhParse { target: target.into(), source })?;
    Ok(rows
        .into_iter()
        .filter(|r| !r.is_draft)
        .map(|r| Candidate { url: r.url, updated: r.updated_at })
        .collect())
}

/// The open pull requests of one repository, with their branches.
pub fn list_refs(repo: &str) -> Result<Vec<Ref>, Error> {
    let out = gh(repo, &["pr", "list", "-R", repo, "--state", "open", "--limit", "1000", "--json", "url,baseRefName,headRefName,isCrossRepository"])?;
    let rows: Vec<RefRow> = parse_rows(&out).map_err(|source| Error::GhParse { target: repo.into(), source })?;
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
