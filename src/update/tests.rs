use super::*;
use self_update::http_client::{HeaderMap, HttpClient, HttpResponse};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Cursor, Write},
    sync::Arc,
};

fn archive(platform: Platform, binary: Option<&[u8]>) -> Vec<u8> {
    let mut files = vec![("rktop/config.toml", &b"servers = []\n"[..])];
    if let Some(binary) = binary {
        files.push((platform.binary_path(), binary));
    }
    if platform == Platform::Windows {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in files {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    } else {
        let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        let mut tar = tar::Builder::new(gzip);
        for (name, bytes) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            tar.append_data(&mut header, name, bytes).unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap()
    }
}

struct Fixture {
    name: &'static str,
    bytes: Vec<u8>,
    digest: Option<String>,
    download_error: bool,
}

impl Fixture {
    fn new(platform: Platform, name: &'static str) -> Self {
        let bytes = archive(platform, Some(b"new executable\n"));
        let hex = Sha256::digest(&bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        Self {
            name,
            bytes,
            digest: Some(format!("sha256:{hex}")),
            download_error: false,
        }
    }

    fn release(&self) -> Release {
        let mut asset = ReleaseAsset::new(self.name, "https://downloads.invalid/package");
        if let Some(digest) = &self.digest {
            asset = asset.with_digest(digest);
        }
        Release::builder()
            .name("v0.1.10")
            .version("0.1.10")
            .date("2026-11-28T00:00:00Z")
            .assets([asset])
            .build()
            .unwrap()
    }
}

struct Response {
    headers: HeaderMap,
    bytes: Vec<u8>,
}

impl HttpResponse for Response {
    fn headers(&self) -> &HeaderMap {
        &self.headers
    }
    fn body(self: Box<Self>) -> Box<dyn io::Read> {
        Box::new(Cursor::new(self.bytes))
    }
}

impl HttpClient for Fixture {
    fn get(
        &self,
        url: &str,
        headers: &HeaderMap,
        timeout: Option<Duration>,
    ) -> self_update::Result<Box<dyn HttpResponse>> {
        assert_eq!(timeout, Some(REQUEST_TIMEOUT));
        let bytes = if url == "https://downloads.invalid/package" {
            assert_eq!(headers["accept"], "application/octet-stream");
            if self.download_error {
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionReset,
                    "fixture download interrupted",
                )
                .into());
            }
            self.bytes.clone()
        } else {
            assert_eq!(
                url,
                "https://api.github.com/repos/Kinetic27/rktop/releases/tags/v0.1.10"
            );
            serde_json::to_vec(&serde_json::json!({
                "tag_name": "v0.1.10", "name": "v0.1.10", "created_at": "2026-11-28T00:00:00Z",
                "assets": [{"name": self.name, "url": "https://downloads.invalid/package", "digest": self.digest}]
            })).unwrap()
        };
        Ok(Box::new(Response {
            headers: HeaderMap::new(),
            bytes,
        }))
    }
}

fn apply_fixture(platform: Platform, fixture: Fixture, succeeds: bool) -> String {
    let directory = tempfile::tempdir().unwrap();
    let executable = directory.path().join("installed-rktop");
    let config = directory.path().join("config.toml");
    fs::write(&executable, b"old executable\n").unwrap();
    fs::write(&config, b"private configuration\n").unwrap();
    let release = fixture.release();
    let mut updater = configured_updater(&executable, platform, "0.1.9");
    updater.http_client(Arc::new(fixture));
    let result = install_portable(&mut updater, platform, &release);
    let error = result
        .as_ref()
        .err()
        .map(|error| format!("{error:#}"))
        .unwrap_or_default();
    assert_eq!(result.is_ok(), succeeds, "{error}");
    assert_eq!(
        fs::read(&executable).unwrap(),
        if succeeds {
            &b"new executable\n"[..]
        } else {
            &b"old executable\n"[..]
        }
    );
    assert_eq!(fs::read(&config).unwrap(), b"private configuration\n");
    error
}

#[test]
fn installs_only_the_verified_executable_for_all_published_archive_formats() {
    for (platform, name) in [
        (Platform::Linux, "rktop_0.1.10_linux_x86_64.tar.gz"),
        (Platform::MacOs, "rktop_0.1.10_macos_x86_64.tar.gz"),
        (Platform::Windows, "rktop_v0.1.10_windows_x86_64.zip"),
    ] {
        apply_fixture(platform, Fixture::new(platform, name), true);
    }
}

#[test]
fn checksum_mismatch_preserves_executable_and_configuration() {
    let mut fixture = Fixture::new(Platform::Linux, "rktop_0.1.10_linux_x86_64.tar.gz");
    // Still a valid archive: skipping verification would actually install the wrong binary.
    fixture.bytes = archive(Platform::Linux, Some(b"tampered executable\n"));
    let error = apply_fixture(Platform::Linux, fixture, false);
    assert!(error.to_lowercase().contains("checksum"), "{error}");
}

#[test]
fn missing_or_malformed_digest_never_installs() {
    for digest in [
        None,
        Some("sha256:invalid".to_string()),
        Some(format!("sha512:{}", "a".repeat(128))),
    ] {
        let mut fixture = Fixture::new(Platform::Linux, "rktop_0.1.10_linux_x86_64.tar.gz");
        fixture.digest = digest;
        let error = apply_fixture(Platform::Linux, fixture, false);
        assert!(error.contains("SHA-256"), "{error}");
    }
}

#[test]
fn missing_asset_does_not_select_a_checksum_sidecar() {
    let fixture = Fixture::new(Platform::Linux, "rktop_0.1.10_linux_x86_64.tar.gz.sha256");
    let error = apply_fixture(Platform::Linux, fixture, false);
    assert!(
        error.contains("has no rktop_0.1.10_linux_x86_64.tar.gz asset"),
        "{error}"
    );
}

#[test]
fn download_failure_preserves_installed_files() {
    let mut fixture = Fixture::new(Platform::Linux, "rktop_0.1.10_linux_x86_64.tar.gz");
    fixture.download_error = true;
    let error = apply_fixture(Platform::Linux, fixture, false);
    assert!(error.contains("fixture download interrupted"), "{error}");
}

#[test]
fn verified_archive_without_executable_does_not_replace_installation() {
    let mut fixture = Fixture::new(Platform::Linux, "rktop_0.1.10_linux_x86_64.tar.gz");
    fixture.bytes = archive(Platform::Linux, None);
    let hex = Sha256::digest(&fixture.bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    fixture.digest = Some(format!("sha256:{hex}"));
    let error = apply_fixture(Platform::Linux, fixture, false);
    assert!(
        !error.to_lowercase().contains("checksum"),
        "must reach archive extraction: {error}"
    );
}

#[test]
fn version_selection_uses_semver_and_never_downgrades() {
    assert!(newer_stable_release("0.1.9", "0.1.10").unwrap());
    assert!(newer_stable_release("0.9.0", "1.0.0").unwrap());
    assert!(!newer_stable_release("0.1.10", "0.1.9").unwrap());
    assert!(!newer_stable_release("0.1.9", "0.1.9").unwrap());
    assert!(!newer_stable_release("0.1.9+local", "0.1.9+release").unwrap());
    assert!(newer_stable_release("0.1.9", "0.2.0-rc.1").is_err());
    assert!(newer_stable_release("0.1.9", "invalid").is_err());
}

#[test]
fn unsupported_platforms_fail_before_release_selection() {
    assert!(Platform::detect("linux", "aarch64").is_err());
    assert!(Platform::detect("macos", "aarch64").is_err());
    assert!(Platform::detect("freebsd", "x86_64").is_err());
}

#[cfg(target_os = "linux")]
#[test]
fn debian_ownership_requires_this_package_and_exact_executable_path() {
    let path = Path::new("/usr/bin/rktop");
    assert!(debian_owner_matches("rktop: /usr/bin/rktop\n", path).unwrap());
    assert!(debian_owner_matches("rktop:amd64: /usr/bin/rktop\n", path).unwrap());
    assert!(debian_owner_matches("other: /usr/bin/rktop\n", path).is_err());
    assert!(debian_owner_matches("rktop:amd64, other: /usr/bin/rktop\n", path).is_err());
    assert!(debian_owner_matches("rktop: /usr/bin/rktop\nother: /usr/bin/rktop\n", path).is_err());
    assert!(!debian_owner_matches("rktop: /usr/bin/rktop-bin\n", path).unwrap());
    assert!(
        !debian_owner_matches("rktop: /usr/bin/rktop\n", Path::new("/home/me/bin/rktop")).unwrap()
    );
}

#[cfg(target_os = "linux")]
#[test]
fn debian_checksum_verification_rejects_changed_package_bytes() {
    let directory = tempfile::tempdir().unwrap();
    let package = directory.path().join("release.deb");
    fs::write(&package, b"hello").unwrap();
    let digest = "2CF24DBA5FB0A30E26E83B2AC5B9E29E1B161E5C1FA7425E73043362938B9824";
    verify_sha256(&package, digest).unwrap();
    fs::write(&package, b"hell0").unwrap();
    assert!(
        verify_sha256(&package, digest)
            .unwrap_err()
            .to_string()
            .contains("SHA-256 verification failed")
    );
}
