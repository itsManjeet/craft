use crate::error::{CraftError, Result};
use crate::manifest::{AdapterKind, FeatureDeps, FeatureDetail, FeatureSpec, FeatureValue};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FeatureOrigin {
    Default,
    Explicit,
    RootOverride,
}

#[derive(Debug, Clone)]
pub struct FeatureRequest {
    pub name: String,
    pub value: FeatureValue,
    pub origin: FeatureOrigin,
    pub requester: String,
}

#[derive(Debug, Clone, Default)]
pub struct ResolvedFeatures {
    pub values: BTreeMap<String, FeatureValue>,
    pub origins: BTreeMap<String, FeatureOrigin>,
    pub requesters: BTreeMap<String, String>,
}

impl ResolvedFeatures {
    pub fn apply(&mut self, req: FeatureRequest) -> Result<()> {
        match (
            self.values.get(&req.name),
            self.origins.get(&req.name).copied(),
        ) {
            (None, _) => {
                self.values.insert(req.name.clone(), req.value);
                self.origins.insert(req.name.clone(), req.origin);
                self.requesters.insert(req.name, req.requester);
                Ok(())
            }
            (Some(existing), Some(existing_origin)) => {
                if req.origin > existing_origin {
                    self.values.insert(req.name.clone(), req.value);
                    self.origins.insert(req.name.clone(), req.origin);
                    self.requesters.insert(req.name, req.requester);
                    Ok(())
                } else if req.origin < existing_origin {
                    Ok(())
                } else if existing == &req.value {
                    Ok(())
                } else if req.origin == FeatureOrigin::Default {
                    Ok(())
                } else {
                    let prev_req = self
                        .requesters
                        .get(&req.name)
                        .cloned()
                        .unwrap_or_else(|| "unknown".to_string());
                    Err(CraftError::feature(format!(
                        "conflicting explicit feature `{}`: `{prev_req}` requested `{existing}`, but `{}` requested `{}` (use `[feature-overrides]` in root Craft.toml to resolve)",
                        req.name, req.requester, req.value
                    )))
                }
            }
            _ => unreachable!(),
        }
    }

    pub fn validate_against(&self, pkg_name: &str, specs: &BTreeMap<String, FeatureSpec>) -> Result<()> {
        for (name, val) in &self.values {
            if let Some(FeatureSpec::Detailed(detail)) = specs.get(name) {
                if !detail.values.is_empty() {
                    if let FeatureValue::Str(s) = val {
                        if !detail.values.contains(s) {
                            return Err(CraftError::feature(format!(
                                "package `{pkg_name}` feature `{name}` value `{s}` is not in allowed values {:?}",
                                detail.values
                            )));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Collects all dependency specs activated by the resolved features of a package.
    pub fn active_depends(&self, specs: &BTreeMap<String, FeatureSpec>) -> Vec<String> {
        let mut out = Vec::new();
        for (name, val) in &self.values {
            let Some(detail) = specs.get(name).and_then(FeatureSpec::as_detail) else {
                continue;
            };
            let Some(ref dep_spec) = detail.depends else {
                continue;
            };
            match dep_spec {
                FeatureDeps::List(list) => {
                    if val.is_enabled() {
                        let tok = val.as_token();
                        for item in list {
                            out.push(substitute(item, name, &tok));
                        }
                    }
                }
                FeatureDeps::ByValue(map) => {
                    let key = val.as_token();
                    if let Some(list) = map.get(&key) {
                        for item in list {
                            out.push(substitute(item, name, &key));
                        }
                    }
                }
            }
        }
        out
    }

    /// Computes configure args for a package given its active adapter.
    pub fn render_adapter_args(
        &self,
        specs: &BTreeMap<String, FeatureSpec>,
        adapter: AdapterKind,
        default_translator: impl Fn(&str, &FeatureValue) -> Vec<String>,
    ) -> Vec<String> {
        let mut args = Vec::new();
        for (name, val) in &self.values {
            let rendered = if let Some(detail) = specs.get(name).and_then(FeatureSpec::as_detail) {
                render_detail_options(detail, adapter, name, val)
            } else {
                None
            };
            match rendered {
                Some(explicit) => args.extend(explicit),
                None => args.extend(default_translator(name, val)),
            }
        }
        args
    }

    /// Collects feature-contributed `cflags`, `ldflags`, and `env` (including `CRAFT_FEATURE_*`).
    pub fn render_flags_and_env(
        &self,
        specs: &BTreeMap<String, FeatureSpec>,
    ) -> (Vec<String>, Vec<String>, BTreeMap<String, String>) {
        let mut cflags = Vec::new();
        let mut ldflags = Vec::new();
        let mut env = BTreeMap::new();

        for (name, val) in &self.values {
            let tok = val.as_token();
            let env_val = match val {
                FeatureValue::Bool(true) => "1".to_string(),
                FeatureValue::Bool(false) => "0".to_string(),
                FeatureValue::Str(s) => s.clone(),
            };
            env.insert(format!("CRAFT_FEATURE_{}", to_upper_snake(name)), env_val);

            if let Some(detail) = specs.get(name).and_then(FeatureSpec::as_detail) {
                if val.is_enabled() {
                    cflags.extend(detail.cflags.iter().map(|s| substitute(s, name, &tok)));
                    ldflags.extend(detail.ldflags.iter().map(|s| substitute(s, name, &tok)));
                }
                for (k, v) in &detail.env {
                    env.insert(k.clone(), substitute(v, name, &tok));
                }
            }
        }

        (cflags, ldflags, env)
    }

    /// Summarizes non-default or explicit features for display (e.g. `craft tree`).
    pub fn summary(&self) -> Vec<String> {
        self.values
            .iter()
            .map(|(k, v)| match v {
                FeatureValue::Bool(true) => k.clone(),
                FeatureValue::Bool(false) => format!("-{k}"),
                FeatureValue::Str(s) => format!("{k}={s}"),
            })
            .collect()
    }
}

fn render_detail_options(
    detail: &FeatureDetail,
    adapter: AdapterKind,
    name: &str,
    val: &FeatureValue,
) -> Option<Vec<String>> {
    let tok = val.as_token();
    if let Some(templates) = detail.adapters.get(&adapter) {
        return Some(templates.iter().map(|t| substitute(t, name, &tok)).collect());
    }
    if !val.is_enabled() && !detail.disabled_option.is_empty() {
        return Some(
            detail
                .disabled_option
                .iter()
                .map(|t| substitute(t, name, &tok))
                .collect(),
        );
    }
    if !detail.option.is_empty() {
        return Some(
            detail
                .option
                .iter()
                .map(|t| substitute(t, name, &tok))
                .collect(),
        );
    }
    None
}

/// Parses a feature assignment string:
/// - `static` -> `("static", Bool(true))`
/// - `-static` -> `("static", Bool(false))`
/// - `static=false` -> `("static", Bool(false))`
/// - `tls=openssl` -> `("tls", Str("openssl"))`
pub fn parse_feature_assignment(raw: &str) -> Result<(String, FeatureValue)> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(CraftError::feature("empty feature specification"));
    }
    if let Some((k, v)) = s.split_once('=') {
        let key = k.trim();
        let val = v.trim();
        if key.is_empty() || val.is_empty() {
            return Err(CraftError::feature(format!("invalid feature assignment `{raw}`")));
        }
        let parsed = match val {
            "true" => FeatureValue::Bool(true),
            "false" => FeatureValue::Bool(false),
            other => FeatureValue::Str(other.to_string()),
        };
        return Ok((key.to_string(), parsed));
    }
    if let Some(rest) = s.strip_prefix('-') {
        let key = rest.trim();
        if key.is_empty() {
            return Err(CraftError::feature(format!("invalid negated feature `{raw}`")));
        }
        return Ok((key.to_string(), FeatureValue::Bool(false)));
    }
    Ok((s.to_string(), FeatureValue::Bool(true)))
}

pub fn apply_defaults(
    resolved: &mut ResolvedFeatures,
    specs: &BTreeMap<String, FeatureSpec>,
    use_defaults: bool,
    pkg_name: &str,
) -> Result<()> {
    for (name, spec) in specs {
        let val = if use_defaults {
            spec.default_value()
        } else {
            match spec.default_value() {
                FeatureValue::Bool(_) => FeatureValue::Bool(false),
                FeatureValue::Str(_) => FeatureValue::Str("none".to_string()),
            }
        };
        resolved.apply(FeatureRequest {
            name: name.clone(),
            value: val,
            origin: FeatureOrigin::Default,
            requester: format!("{pkg_name} default"),
        })?;
    }
    Ok(())
}

pub fn substitute(template: &str, name: &str, value: &str) -> String {
    template
        .replace("{name}", name)
        .replace("{value}", value)
}

pub fn to_upper_snake(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect()
}
