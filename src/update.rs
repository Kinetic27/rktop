use std::{env, path::Path, time::Duration};

use anyhow::{Context, Result, bail};
use self_update::{Checksum, Release, ReleaseAsset, UpdateStrategy, backends::github};
use semver::Version;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Platform {
    Linux,
    MacOs,
    Windows,
}

impl Platform {
    fn detect(os: &str, arch: &str) -> Result<Self> {
        match (os, arch) {
            ("linux", "x86_64") => Ok(Self::Linux),
            ("macos", "x86_64") => Ok(Self::MacOs),
            ("windows", "x86_64") => Ok(Self::Windows),
            _ => bail!("rktop update has no published package for {os}/{arch}"),
        }
    }

    fn archive_name(self, version: &str) -> String {
        match self {
            Self::Linux => format!("rktop_{version}_linux_x86_64.tar.gz"),
            Self::MacOs => format!("rktop_{version}_macos_x86_64.tar.gz"),
            Self::Windows => format!("rktop_v{version}_windows_x86_64.zip"),
        }
    }

    fn binary_path(self) -> &'static str {
        match self {
            Self::Windows => "rktop/rktop.exe",
            Self::Linux | Self::MacOs => "rktop/rktop",
        }
    }
}

fn newer_stable_release(current: &str, latest: &str) -> Result<bool> {
    let current = Version::parse(current).context("invalid running rktop version")?;
    let latest = Version::parse(latest).context("invalid GitHub release version")?;
    if !latest.pre.is_empty() {
        bail!("refusing to install a prerelease with rktop update");
    }
    // Build metadata does not establish a newer software version.
    Ok(latest.cmp_precedence(&current).is_gt())
}

fn release_asset<'a>(release: &'a Release, name: &str) -> Result<&'a ReleaseAsset> {
    release
        .assets()
        .iter()
        .find(|asset| asset.name() == name)
        .with_context(|| {
            format!(
                "release v{} has no {name} asset; no files were changed",
                release.version()
            )
        })
}

fn required_checksum(asset: &ReleaseAsset) -> Result<Checksum> {
    let digest = asset
        .digest()
        .with_context(|| format!("{} has no SHA-256 digest", asset.name()))?;
    let hex = digest
        .strip_prefix("sha256:")
        .context("release asset digest is not SHA-256")?;
    if hex.len() != 64 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        bail!("{} has an invalid SHA-256 digest", asset.name());
    }
    Ok(Checksum::parse_digest(digest)?)
}

fn configured_updater(
    executable: &Path,
    platform: Platform,
    current: &str,
) -> github::UpdateBuilder {
    let mut builder = github::Update::configure();
    builder
        .repo_owner("Kinetic27")
        .repo_name("rktop")
        .bin_name("rktop")
        .bin_install_path(executable)
        .bin_path_in_archive(platform.binary_path())
        .current_version(current)
        .update_strategy(UpdateStrategy::Latest)
        .timeout(REQUEST_TIMEOUT)
        .retries(0)
        .no_confirm(true)
        .show_output(false);
    builder
}

fn install_portable(
    builder: &mut github::UpdateBuilder,
    platform: Platform,
    release: &Release,
) -> Result<()> {
    let name = platform.archive_name(release.version());
    let checksum = required_checksum(release_asset(release, &name)?)?;
    builder
        .release_tag(format!("v{}", release.version()))
        .asset_matcher(move |assets| assets.iter().find(|asset| asset.name() == name).cloned())
        .verify_checksum(checksum)
        .verify_release_digest(true)
        .check_install_path_writable(true);
    let status = builder
        .build()?
        .update()
        .context("could not install rktop update; check executable-directory write permissions")?;
    if !matches!(status, self_update::VersionStatus::Updated(_)) {
        bail!("the requested newer release was not installed");
    }
    Ok(())
}

pub fn run() -> Result<()> {
    let platform = Platform::detect(env::consts::OS, env::consts::ARCH)?;
    let executable = env::current_exe()?
        .canonicalize()
        .context("could not resolve the running executable")?;
    let current = env!("CARGO_PKG_VERSION");
    println!("Current version: {current}");
    let mut builder = configured_updater(&executable, platform, current);
    let releases = builder
        .build()?
        .get_latest_release()
        .context("could not check the latest GitHub release")?;
    let release = releases
        .latest()
        .context("GitHub returned no stable rktop release")?;
    if !newer_stable_release(current, release.version())? {
        println!("rktop {current} is up to date.");
        return Ok(());
    }
    println!("New version available: {}", release.version());
    #[cfg(target_os = "linux")]
    if debian_owned(&executable)? {
        install_debian(release)?;
        println!(
            "Updated to {}. Restart running rktop dashboards.",
            release.version()
        );
        return Ok(());
    }
    install_portable(&mut builder, platform, release)?;
    println!(
        "Updated to {}. Restart running rktop dashboards.",
        release.version()
    );
    Ok(())
}

#[cfg(target_os = "linux")]
fn debian_owner_matches(output: &str, executable: &Path) -> Result<bool> {
    let mut owned = false;
    for line in output.lines() {
        let Some((owner, path)) = line.split_once(": ") else {
            continue;
        };
        if path != executable.to_string_lossy() {
            continue;
        }
        if !owner
            .split(',')
            .all(|package| package.trim().split(':').next() == Some("rktop"))
        {
            bail!(
                "{} is owned by Debian package {owner}; use that package's update mechanism instead",
                executable.display()
            );
        }
        owned = true;
    }
    Ok(owned)
}

#[cfg(target_os = "linux")]
fn debian_owned(executable: &Path) -> Result<bool> {
    use std::{io, process::Command};
    let output = match Command::new("dpkg-query")
        .arg("--search")
        .arg(executable)
        .output()
    {
        Ok(output) => output,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error).context("could not inspect Debian package ownership"),
    };
    match output.status.code() {
        Some(0) => debian_owner_matches(&String::from_utf8(output.stdout)?, executable),
        Some(1) => Ok(false),
        _ => bail!(
            "dpkg-query failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ),
    }
}

#[cfg(target_os = "linux")]
fn install_debian(release: &Release) -> Result<()> {
    use std::{fs::File, process::Command};

    let name = format!("rktop_{}_amd64.deb", release.version());
    let asset = release_asset(release, &name)?;
    let Checksum::Sha256(expected) = required_checksum(asset)? else {
        unreachable!()
    };
    let identity = Command::new("id")
        .arg("-u")
        .output()
        .context("could not determine installation privileges")?;
    if !identity.status.success() || identity.stdout != b"0\n" {
        bail!("this executable is managed by Debian; run sudo rktop update to update the package");
    }
    let temporary = tempfile::Builder::new().prefix("rktop-update-").tempdir()?;
    let package = temporary.path().join(name);
    let mut destination = File::create(&package)?;
    self_update::Download::from_url(asset.download_url())
        .request_header("Accept", "application/octet-stream")
        .timeout(REQUEST_TIMEOUT)
        .max_download_size(128 * 1024 * 1024)
        .download_to(&mut destination)
        .context("could not download Debian update")?;
    drop(destination);
    verify_sha256(&package, &expected)?;
    let status = Command::new("dpkg")
        .arg("--install")
        .arg(&package)
        .status()
        .context("could not start dpkg")?;
    if !status.success() {
        bail!("dpkg failed to install rktop: {status}; inspect the package-manager output");
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn verify_sha256(package: &Path, expected: &str) -> Result<()> {
    use sha2::{Digest, Sha256};
    use std::{fs::File, io::Read};

    let mut file = File::open(&package)?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
    }
    let mut expected_bytes = [0; 32];
    for (index, byte) in expected_bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&expected[index * 2..index * 2 + 2], 16)?;
    }
    if hash.finalize()[..] != expected_bytes[..] {
        bail!("SHA-256 verification failed; the installed package was not changed");
    }
    Ok(())
}

#[cfg(test)]
mod tests;
