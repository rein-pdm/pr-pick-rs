use crate::error::{Error, Shared};

/// Turn a target (owner, owner/repo, or GitHub URL) into `owner` or `owner/repo`.
pub fn normalize(raw: &str) -> Result<String, Error> {
    let mut t = raw;
    if t.starts_with("http")
        && let Some(i) = t.find("://")
    {
        t = &t[i + 3..];
    }
    t = t.strip_prefix("www.").unwrap_or(t);
    t = t.strip_prefix("github.com/").unwrap_or(t);
    t = t.strip_suffix('/').unwrap_or(t);
    t = t.strip_suffix(".git").unwrap_or(t);

    let parts: Vec<&str> = t.split('/').collect();
    let valid_part = |p: &&str| {
        !p.is_empty()
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    };
    if parts.len() > 2 || !parts.iter().all(valid_part) {
        return Err(Shared::BadTarget {
            target: raw.to_string(),
        }
        .into());
    }
    Ok(t.to_string())
}

#[cfg(test)]
mod tests {
    use super::normalize;

    #[test]
    fn keeps_plain_owner_and_repo() {
        assert_eq!(normalize("fideslayer").unwrap(), "fideslayer");
        assert_eq!(normalize("fideslayer/web").unwrap(), "fideslayer/web");
    }

    #[test]
    fn strips_url_parts() {
        assert_eq!(
            normalize("https://github.com/fideslayer/web/").unwrap(),
            "fideslayer/web"
        );
        assert_eq!(
            normalize("https://www.github.com/fideslayer/web.git").unwrap(),
            "fideslayer/web"
        );
    }

    #[test]
    fn rejects_bad_targets() {
        assert!(normalize("a/b/c").is_err());
        assert!(normalize("a b").is_err());
        assert!(normalize("").is_err());
    }
}
