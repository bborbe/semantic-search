//! The scope map: which roots a request may see.

use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};

use crate::pyyaml::{safe_load, Value};

/// Why a request's scope was refused.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScopeError {
    Missing,
    Unknown,
}

impl ScopeError {
    pub fn token(self) -> &'static str {
        match self {
            ScopeError::Missing => "MISSING_SCOPE",
            ScopeError::Unknown => "UNKNOWN_SCOPE",
        }
    }
}

/// Scope names with their roots, in file order.
#[derive(Clone, Debug)]
pub struct ScopeMap(Vec<(String, Vec<PathBuf>)>);

impl ScopeMap {
    /// The configured file, and where that setting came from.
    pub fn location() -> Result<(PathBuf, &'static str)> {
        match std::env::var_os("SEMANTIC_SCOPE_MAP").filter(|v| !v.is_empty()) {
            Some(path) => Ok((path.into(), "env")),
            None => {
                let home = std::env::var_os("HOME").context("HOME is not set")?;
                Ok((
                    Path::new(&home).join(".config/semantic-search/config.yaml"),
                    "default",
                ))
            }
        }
    }

    pub fn load(file: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(file)
            .with_context(|| format!("cannot read scope map {}", file.display()))?;
        Self::parse(&raw).with_context(|| format!("scope map {}", file.display()))
    }

    fn parse(raw: &str) -> Result<Self> {
        let data = safe_load(raw)?;
        let Some(Value::Map(entries)) = data.get("scopes") else {
            bail!("must be a mapping with a 'scopes' mapping");
        };
        ensure!(
            !entries.is_empty(),
            "'scopes' must declare at least one scope"
        );
        let mut scopes = Vec::new();
        for (name, roots) in entries {
            let Value::Str(name) = name else {
                bail!("scope name must be a string, got {}", name.py_str());
            };
            let Value::List(roots) = roots else {
                bail!("scope {name:?} must be a list of roots");
            };
            ensure!(!roots.is_empty(), "scope {name:?} has no roots");
            let roots = roots.iter().map(|root| match root {
                Value::Str(root) if Path::new(root).is_absolute() => Ok(PathBuf::from(root)),
                other => bail!(
                    "scope {name:?} root {:?} is not an absolute path",
                    other.py_str()
                ),
            });
            scopes.push((name.clone(), roots.collect::<Result<_>>()?));
        }
        Ok(Self(scopes))
    }

    /// Fail when a root cannot be used on this machine.
    pub fn validate(&self) -> Result<()> {
        for (name, roots) in &self.0 {
            for root in roots {
                std::fs::read_dir(root).with_context(|| {
                    format!("scope {name:?} root {} is not usable", root.display())
                })?;
            }
        }
        Ok(())
    }

    /// Every root once, in order of first appearance.
    pub fn union(&self) -> Vec<PathBuf> {
        unique(self.0.iter().flat_map(|(_, roots)| roots))
    }

    /// The roots of all scopes a query string names.
    pub fn resolve(&self, query: &str) -> Result<Vec<PathBuf>, ScopeError> {
        let names: Vec<_> = parameters(query)
            .filter(|(key, value)| key == "scope" && !value.trim().is_empty())
            .map(|(_, value)| value)
            .collect();
        if names.is_empty() {
            log::warn!("Scope refused: the request names no scope");
            return Err(ScopeError::Missing);
        }
        let mut roots = Vec::new();
        for name in names {
            match self.0.iter().find(|(known, _)| *known == name) {
                Some((_, found)) => roots.extend(found),
                None => {
                    log::warn!("Scope refused: unknown scope {name:?}");
                    return Err(ScopeError::Unknown);
                }
            }
        }
        Ok(unique(roots))
    }
}

fn unique<'a>(roots: impl IntoIterator<Item = &'a PathBuf>) -> Vec<PathBuf> {
    let mut seen: Vec<PathBuf> = Vec::new();
    for root in roots {
        if !seen.contains(root) {
            seen.push(root.clone());
        }
    }
    seen
}

/// The decoded parameters of a query string.
pub fn parameters(query: &str) -> impl Iterator<Item = (String, String)> + '_ {
    form_urlencoded::parse(query.as_bytes()).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_names_to_the_union_of_their_roots() {
        let map = ScopeMap::parse("scopes:\n  a: [/x, /y]\n  b: [/y, /z]\n").unwrap();
        let paths = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert_eq!(map.union(), paths(&["/x", "/y", "/z"]));
        assert_eq!(
            map.resolve("q=1&scope=b&scope=a&scope="),
            Ok(paths(&["/y", "/z", "/x"]))
        );
        assert_eq!(map.resolve("q=1"), Err(ScopeError::Missing));
        assert_eq!(map.resolve("scope=%20"), Err(ScopeError::Missing));
        assert_eq!(map.resolve("scope=a&scope=c"), Err(ScopeError::Unknown));
        assert_eq!(map.resolve("scope=a,b"), Err(ScopeError::Unknown));
    }

    #[test]
    fn refuses_malformed_maps() {
        for raw in [
            "",
            "x: 1",
            "scopes: {}",
            "scopes: {a: []}",
            "scopes: {a: [rel]}",
            "scopes: {1: [/x]}",
            "scopes: {a: /x}",
        ] {
            assert!(ScopeMap::parse(raw).is_err(), "{raw}");
        }
        let map = ScopeMap::parse("scopes: {a: [/no/such/folder]}").unwrap();
        assert!(format!("{:#}", map.validate().unwrap_err()).contains("/no/such/folder"));
    }
}
