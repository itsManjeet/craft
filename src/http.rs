use crate::error::{CraftError, Result};
use crate::process::{CmdSpec, run_allow_fail};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub not_modified: bool,
    pub etag: Option<String>,
}

/// Minimal HTTP download abstraction so `curl` CLI can be swapped for `ureq` later.
pub trait HttpClient: Send + Sync {
    fn download(
        &self,
        url: &str,
        dest: &Path,
        if_none_match: Option<&str>,
    ) -> Result<HttpResponse>;
}

/// Portable `curl` CLI client using manual `-D <headers>` + `If-None-Match` ETag handling
/// so it works on older `curl < 7.68` without `--etag-save`/`--etag-compare`.
#[derive(Debug, Default, Clone)]
pub struct CurlClient;

impl CurlClient {
    pub fn new() -> Self {
        Self
    }
}

impl HttpClient for CurlClient {
    fn download(
        &self,
        url: &str,
        dest: &Path,
        if_none_match: Option<&str>,
    ) -> Result<HttpResponse> {
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| CraftError::io(parent, e))?;
        }

        let unique = format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let parent = dest.parent().unwrap_or_else(|| Path::new("."));
        let header_tmp = parent.join(format!(".craft-hdr-{unique}"));
        let body_tmp = parent.join(format!(".craft-tmp-{unique}"));

        let mut spec = CmdSpec::new("curl")
            .arg("-sSL")
            .arg("--connect-timeout")
            .arg("20")
            .arg("-D")
            .arg(header_tmp.to_string_lossy().into_owned())
            .arg("-o")
            .arg(body_tmp.to_string_lossy().into_owned())
            .arg("-w")
            .arg("%{http_code}");

        if let Some(etag) = if_none_match {
            spec = spec.arg("-H").arg(format!("If-None-Match: {etag}"));
        }
        spec = spec.arg(url);

        let output = run_allow_fail(&spec);
        let raw_headers = fs::read_to_string(&header_tmp).unwrap_or_default();
        let _ = fs::remove_file(&header_tmp);

        let output = match output {
            Ok(out) => out,
            Err(err) => {
                let _ = fs::remove_file(&body_tmp);
                return Err(CraftError::Http {
                    url: url.to_string(),
                    message: err.to_string(),
                });
            }
        };

        if output.status_code != Some(0) {
            let _ = fs::remove_file(&body_tmp);
            return Err(CraftError::Http {
                url: url.to_string(),
                message: format!(
                    "curl exited with {:?}: {}",
                    output.status_code,
                    output.stderr.trim()
                ),
            });
        }

        let status: u16 = output
            .stdout
            .trim()
            .parse()
            .map_err(|_| CraftError::Http {
                url: url.to_string(),
                message: format!("invalid HTTP status from curl: `{}`", output.stdout.trim()),
            })?;

        let etag = parse_last_etag(&raw_headers);

        if status == 304 {
            let _ = fs::remove_file(&body_tmp);
            return Ok(HttpResponse {
                status,
                not_modified: true,
                etag: etag.or_else(|| if_none_match.map(ToOwned::to_owned)),
            });
        }

        if !(200..300).contains(&status) {
            let _ = fs::remove_file(&body_tmp);
            return Err(CraftError::Http {
                url: url.to_string(),
                message: format!("HTTP {status}"),
            });
        }

        fs::rename(&body_tmp, dest).map_err(|e| {
            let _ = fs::remove_file(&body_tmp);
            CraftError::io(dest, e)
        })?;

        Ok(HttpResponse {
            status,
            not_modified: false,
            etag,
        })
    }
}

/// Parses the final `ETag` header across redirect chains (case-insensitive).
pub fn parse_last_etag(headers: &str) -> Option<String> {
    let mut found = None;
    for line in headers.lines() {
        let trimmed = line.trim();
        if let Some((name, value)) = trimmed.split_once(':') {
            if name.trim().eq_ignore_ascii_case("etag") {
                let v = value.trim();
                if !v.is_empty() {
                    found = Some(v.to_string());
                }
            }
        }
    }
    found
}

/// Helper for caching a downloaded file together with a sidecar `.etag` file.
pub fn fetch_with_etag(
    client: &dyn HttpClient,
    url: &str,
    dest: &Path,
) -> Result<HttpResponse> {
    let etag_path = dest.with_extension(
        dest.extension()
            .map(|e| format!("{}.etag", e.to_string_lossy()))
            .unwrap_or_else(|| "etag".to_string()),
    );

    let cached_etag = if dest.exists() {
        fs::read_to_string(&etag_path)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    } else {
        None
    };

    let resp = client.download(url, dest, cached_etag.as_deref())?;
    if !resp.not_modified {
        if let Some(ref etag) = resp.etag {
            if let Some(parent) = etag_path.parent() {
                fs::create_dir_all(parent).map_err(|e| CraftError::io(parent, e))?;
            }
            fs::write(&etag_path, etag).map_err(|e| CraftError::io(&etag_path, e))?;
        }
    }
    Ok(resp)
}
