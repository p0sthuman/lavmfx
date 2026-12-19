//! Update check and one-click install from GitHub Releases.
//!
//! Trust chain: the release's `SHA256SUMS-<v>.txt` is signed with minisign
//! (`SHA256SUMS-<v>.txt.minisig`, public key in `update-key.pub`); the checksum
//! list then vouches for the downloaded package. A download that fails either
//! step is deleted and never applied.
//!
//! Only installs we own are replaced: an AppImage (swapped in place) and the
//! per-user Windows installer (re-run over the old one). Zip / tar / distro
//! builds just get a link to the release page.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};

/// Public key (minisign `.pub` file) the release checksums must be signed with.
/// Empty or invalid → updates are listed but never installed.
const PUBLIC_KEY: &str = include_str!("../update-key.pub");

// The list, not `/releases/latest`: that one skips pre-releases, which is what every release is so far.
const DEFAULT_API: &str = "https://api.github.com/repos/p0sthuman/lavmfx/releases?per_page=10";
const PAGE_URL: &str = "https://github.com/p0sthuman/lavmfx/releases/latest";
/// Largest download we accept.
const MAX_BYTES: u64 = 1 << 30;
/// Time between automatic checks.
pub const CHECK_INTERVAL_SECS: u64 = 24 * 3600;

pub type Result<T> = std::result::Result<T, String>;

#[derive(Debug, Clone, PartialEq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: Version,
    pub notes: String,
    pub page_url: String,
    pub assets: Vec<Asset>,
}

/// How this copy of the app was installed, which decides what "Install" does.
#[derive(Debug, Clone, PartialEq)]
pub enum InstallKind {
    /// Running from this `.AppImage` file.
    AppImage(PathBuf),
    /// Per-user Windows installer (the folder holds Inno's uninstaller).
    WindowsInstaller,
    /// zip / tar / distro build: update by hand.
    Portable,
}

impl InstallKind {
    pub fn can_install(&self) -> bool {
        !matches!(self, InstallKind::Portable)
    }
}

/// Decides the kind from the environment and the executable's folder.
pub fn install_kind(appimage: Option<&Path>, exe: Option<&Path>) -> InstallKind {
    if cfg!(target_os = "linux")
        && let Some(a) = appimage
    {
        return InstallKind::AppImage(a.to_owned());
    }
    if cfg!(windows)
        && let Some(dir) = exe.and_then(Path::parent)
        && dir.join("unins000.exe").is_file()
    {
        return InstallKind::WindowsInstaller;
    }
    InstallKind::Portable
}

/// Install kind of the running process.
pub fn current_install_kind() -> InstallKind {
    let appimage = std::env::var_os("APPIMAGE").map(PathBuf::from);
    install_kind(appimage.as_deref(), std::env::current_exe().ok().as_deref())
}

/// True when an automatic check is due (`last` = unix seconds of the previous one, 0 = never).
pub fn due(last: u64, now: u64) -> bool {
    last == 0 || now < last || now - last >= CHECK_INTERVAL_SECS
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Deserialize)]
struct ApiRelease {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<ApiAsset>,
}

#[derive(Deserialize)]
struct ApiAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

/// Parses GitHub release JSON: one release, or a list (the newest version wins).
/// Drafts are refused; pre-releases count, as the project publishes only those so far.
pub fn parse_release(json: &str) -> Result<Release> {
    if json.trim_start().starts_with('[') {
        let list: Vec<serde_json::Value> = serde_json::from_str(json).map_err(|e| format!("release JSON: {e}"))?;
        return list
            .into_iter()
            .filter_map(|v| parse_release(&v.to_string()).ok())
            .max_by(|a, b| a.version.cmp(&b.version))
            .ok_or_else(|| "no release found".into());
    }
    let r: ApiRelease = serde_json::from_str(json).map_err(|e| format!("release JSON: {e}"))?;
    if r.draft {
        return Err("draft release".into());
    }
    let version = Version::parse(r.tag_name.trim_start_matches('v')).map_err(|e| format!("tag {}: {e}", r.tag_name))?;
    Ok(Release {
        version,
        notes: r.body.unwrap_or_default(),
        page_url: r.html_url.unwrap_or_else(|| PAGE_URL.to_owned()),
        assets: r
            .assets
            .into_iter()
            .map(|a| Asset {
                name: a.name,
                url: a.browser_download_url,
                size: a.size,
            })
            .collect(),
    })
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .user_agent("lavmfx-updater")
        .timeout_global(Some(std::time::Duration::from_secs(600)))
        .build()
        .into()
}

fn get(url: &str) -> Result<ureq::http::Response<ureq::Body>> {
    agent().get(url).call().map_err(|e| format!("{url}: {e}"))
}

/// Asks GitHub for the latest release; `Some` only when it is newer than `current`.
/// `LAVMFX_UPDATE_URL` replaces the API address (tests, screenshots).
pub fn check(current: &str) -> Result<Option<Release>> {
    let url = std::env::var("LAVMFX_UPDATE_URL").unwrap_or_else(|_| DEFAULT_API.to_owned());
    let body = get(&url)?.body_mut().read_to_string().map_err(|e| e.to_string())?;
    let release = parse_release(&body)?;
    let current = Version::parse(current).map_err(|e| e.to_string())?;
    Ok((release.version > current).then_some(release))
}

/// The package file for this install kind.
pub fn package_for<'a>(release: &'a Release, kind: &InstallKind) -> Option<&'a Asset> {
    let suffix = match kind {
        InstallKind::AppImage(_) => ".AppImage",
        InstallKind::WindowsInstaller => "-setup.exe",
        InstallKind::Portable => return None,
    };
    release.assets.iter().find(|a| a.name.ends_with(suffix))
}

fn asset<'a>(release: &'a Release, name: &str) -> Result<&'a Asset> {
    release
        .assets
        .iter()
        .find(|a| a.name == name)
        .ok_or_else(|| format!("release has no {name}"))
}

/// Checks `sums` against its minisign signature and returns the hash listed for `file`.
pub fn verified_hash(sums: &str, signature: &str, public_key: &str, file: &str) -> Result<String> {
    let pk = minisign_verify::PublicKey::from_base64(
        public_key
            .lines()
            .find(|l| !l.starts_with("untrusted comment"))
            .unwrap_or("")
            .trim(),
    )
    .map_err(|e| format!("update key not usable: {e}"))?;
    let sig = minisign_verify::Signature::decode(signature).map_err(|e| format!("signature: {e}"))?;
    pk.verify(sums.as_bytes(), &sig, false)
        .map_err(|e| format!("signature does not match: {e}"))?;
    sums.lines()
        .filter_map(|l| l.split_once(char::is_whitespace))
        .find(|(_, n)| n.trim().trim_start_matches('*') == file)
        .map(|(h, _)| h.to_ascii_lowercase())
        .ok_or_else(|| format!("{file} is not in the signed checksum list"))
}

/// Downloads `url` into `dest`, returning the SHA-256 of what was written.
fn fetch_to(url: &str, dest: &Path, progress: &dyn Fn(u64, u64)) -> Result<String> {
    let mut resp = get(url)?;
    let total = resp.body().content_length().unwrap_or(0);
    if total > MAX_BYTES {
        return Err("download too large".into());
    }
    let mut reader = resp.body_mut().as_reader();
    let mut out = std::fs::File::create(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut done = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        done += n as u64;
        if done > MAX_BYTES {
            return Err("download too large".into());
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        progress(done, total);
    }
    out.flush().map_err(|e| e.to_string())?;
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Downloads the package for `kind` into `dir` and verifies it against the signed
/// checksum list. The file is deleted when verification fails.
pub fn download(
    release: &Release,
    kind: &InstallKind,
    dir: &Path,
    public_key: &str,
    progress: &dyn Fn(u64, u64),
) -> Result<PathBuf> {
    let pkg = package_for(release, kind).ok_or("no package for this install")?;
    let sums_name = format!("SHA256SUMS-{}.txt", release.version);
    let sums = get(&asset(release, &sums_name)?.url)?
        .body_mut()
        .read_to_string()
        .map_err(|e| e.to_string())?;
    let sig = get(&asset(release, &format!("{sums_name}.minisig"))?.url)?
        .body_mut()
        .read_to_string()
        .map_err(|e| e.to_string())?;
    let expected = verified_hash(&sums, &sig, public_key, &pkg.name)?;

    // Never trust a file name from the network as a path.
    let safe = Path::new(&pkg.name).file_name().ok_or("bad asset name")?;
    let dest = dir.join(format!("{}.part", safe.to_string_lossy()));
    let actual = fetch_to(&pkg.url, &dest, progress).inspect_err(|_| {
        let _ = std::fs::remove_file(&dest);
    })?;
    if actual != expected {
        let _ = std::fs::remove_file(&dest);
        return Err("download does not match the signed checksum".into());
    }
    Ok(dest)
}

/// The key compiled into this build.
pub fn public_key() -> &'static str {
    PUBLIC_KEY
}

/// Replaces `target` (the running `.AppImage`) with the verified `new` file.
/// `new` must be on the same file system (use the target's folder for `download`).
pub fn apply_appimage(new: &Path, target: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(new, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    }
    // Renaming over a running executable is fine on Linux: the old inode lives on until exit.
    std::fs::rename(new, target).map_err(|e| format!("{}: {e}", target.display()))
}

/// Starts the downloaded per-user installer silently; with `relaunch` it starts the
/// app again when it is done (see `ShouldRelaunch` in `windows-installer.iss`).
pub fn launch_installer(setup: &Path, relaunch: bool) -> Result<()> {
    std::process::Command::new(setup)
        .args(["/SILENT", "/CLOSEAPPLICATIONS"])
        .arg(format!("/RELAUNCH={}", u8::from(relaunch)))
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("{}: {e}", setup.display()))
}

/// Starts a fresh copy of the app (after an AppImage swap).
pub fn relaunch(exe: &Path) -> Result<()> {
    std::process::Command::new(exe)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("{}: {e}", exe.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = r#"{"tag_name":"v0.4.0","body":"notes","html_url":"https://example.org/r","draft":false,"prerelease":false,
        "assets":[{"name":"lavmfx-0.4.0-linux-x86_64.AppImage","browser_download_url":"http://x/a","size":5},
                  {"name":"lavmfx-0.4.0-windows-x86_64-setup.exe","browser_download_url":"http://x/s","size":6}]}"#;

    #[test]
    fn parses_release() {
        let r = parse_release(JSON).unwrap();
        assert_eq!(r.version, Version::new(0, 4, 0));
        assert_eq!(r.assets.len(), 2);
        assert!(r.version > Version::new(0, 3, 2));
        assert!(parse_release(&JSON.replace("\"draft\":false", "\"draft\":true")).is_err());
        let list = format!(
            "[{},{},{}]",
            JSON.replace("v0.4.0", "v0.3.9"),
            JSON,
            JSON.replace("v0.4.0", "v0.5.0")
                .replace("\"draft\":false", "\"draft\":true")
        );
        assert_eq!(parse_release(&list).unwrap().version, Version::new(0, 4, 0));
        assert!(parse_release(&JSON.replace("v0.4.0", "nightly")).is_err());
    }

    #[test]
    fn picks_package_by_kind() {
        let r = parse_release(JSON).unwrap();
        let a = package_for(&r, &InstallKind::AppImage("/x".into())).unwrap();
        assert!(a.name.ends_with(".AppImage"));
        assert!(
            package_for(&r, &InstallKind::WindowsInstaller)
                .unwrap()
                .name
                .ends_with("-setup.exe")
        );
        assert!(package_for(&r, &InstallKind::Portable).is_none());
    }

    #[test]
    fn detects_install_kind() {
        let k = install_kind(Some(Path::new("/a/lavmfx.AppImage")), None);
        assert_eq!(k.can_install(), cfg!(target_os = "linux"));
        assert_eq!(
            install_kind(None, Some(Path::new("/nowhere/lavmfx"))),
            InstallKind::Portable
        );
    }

    #[test]
    fn throttles_checks() {
        assert!(due(0, 100));
        assert!(!due(100, 100 + CHECK_INTERVAL_SECS - 1));
        assert!(due(100, 100 + CHECK_INTERVAL_SECS));
        assert!(due(500, 100)); // clock went backwards
    }

    fn signed(sums: &str) -> (String, String) {
        let kp = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
        let sig = minisign::sign(Some(&kp.pk), &kp.sk, std::io::Cursor::new(sums), None, None).unwrap();
        (kp.pk.to_box().unwrap().to_string(), sig.to_string())
    }

    #[test]
    fn signature_gates_the_checksum_list() {
        let sums = "AbC123  pkg.AppImage\nff00  other.zip\n";
        let (pk, sig) = signed(sums);
        assert_eq!(verified_hash(sums, &sig, &pk, "pkg.AppImage").unwrap(), "abc123");
        assert!(verified_hash(sums, &sig, &pk, "missing").is_err());
        // Tampered list, wrong key, unusable key.
        assert!(verified_hash(&sums.replace("AbC123", "000000"), &sig, &pk, "pkg.AppImage").is_err());
        let (other_pk, _) = signed(sums);
        assert!(verified_hash(sums, &sig, &other_pk, "pkg.AppImage").is_err());
        assert!(verified_hash(sums, &sig, "", "pkg.AppImage").is_err());
    }

    /// The shipped key verifies a real release: the checksum list and its
    /// signature as published for 0.3.4, made with the maintainer's
    /// minisign (SLH-DSA keys by default since minisign 2).
    #[test]
    fn release_key_verifies_a_real_release() {
        let sums = include_str!("../testdata/SHA256SUMS-0.3.4.txt");
        let sig = include_str!("../testdata/SHA256SUMS-0.3.4.txt.minisig");
        let file = "lavmfx-0.3.4-linux-x86_64.AppImage";
        let want = sums
            .lines()
            .find(|l| l.ends_with(file))
            .and_then(|l| l.split_whitespace().next())
            .unwrap();
        assert_eq!(verified_hash(sums, sig, PUBLIC_KEY, file).unwrap(), want);
        let forged = sums.replacen(want, &"0".repeat(64), 1);
        assert!(
            verified_hash(&forged, sig, PUBLIC_KEY, file).is_err(),
            "a changed list fails"
        );
    }

    #[test]
    fn download_end_to_end_and_tamper() {
        let payload = b"pretend appimage".to_vec();
        let hash: String = Sha256::digest(&payload).iter().map(|b| format!("{b:02x}")).collect();
        let sums = format!("{hash}  lavmfx-0.4.0-linux-x86_64.AppImage\n");
        let (pk, sig) = signed(&sums);

        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let (p2, s2, g2) = (payload.clone(), sums.clone(), sig.clone());
        std::thread::spawn(move || {
            for req in server.incoming_requests() {
                let body = match req.url() {
                    "/pkg" => p2.clone(),
                    "/sums" => s2.clone().into_bytes(),
                    "/sig" => g2.clone().into_bytes(),
                    "/bad" => b"tampered".to_vec(),
                    _ => Vec::new(),
                };
                let _ = req.respond(tiny_http::Response::from_data(body));
            }
        });
        let base = format!("http://127.0.0.1:{port}");
        let mk = |pkg: &str| Release {
            version: Version::new(0, 4, 0),
            notes: String::new(),
            page_url: String::new(),
            assets: vec![
                Asset {
                    name: "lavmfx-0.4.0-linux-x86_64.AppImage".into(),
                    url: format!("{base}/{pkg}"),
                    size: 0,
                },
                Asset {
                    name: "SHA256SUMS-0.4.0.txt".into(),
                    url: format!("{base}/sums"),
                    size: 0,
                },
                Asset {
                    name: "SHA256SUMS-0.4.0.txt.minisig".into(),
                    url: format!("{base}/sig"),
                    size: 0,
                },
            ],
        };
        let dir = std::env::temp_dir().join(format!("lavmfx-update-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let kind = InstallKind::AppImage(dir.join("app.AppImage"));

        let ok = download(&mk("pkg"), &kind, &dir, &pk, &|_, _| {}).unwrap();
        assert_eq!(std::fs::read(&ok).unwrap(), payload);
        std::fs::write(dir.join("app.AppImage"), b"old").unwrap();
        apply_appimage(&ok, &dir.join("app.AppImage")).unwrap();
        assert_eq!(std::fs::read(dir.join("app.AppImage")).unwrap(), payload);

        let err = download(&mk("bad"), &kind, &dir, &pk, &|_, _| {}).unwrap_err();
        assert!(err.contains("checksum"), "{err}");
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(leftovers.len(), 1, "failed download must be deleted: {leftovers:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
