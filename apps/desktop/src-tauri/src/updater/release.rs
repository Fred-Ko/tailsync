use semver::Version;
use std::cmp::Ordering;
use tauri::utils::config::BundleType;

const DOWNLOADS: &str = "https://github.com/Fred-Ko/tailsync/releases/download";

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Target {
    pub name: &'static str,
    suffix: &'static str,
}

impl Target {
    pub fn resolve(os: &str, arch: &str, bundle: Option<BundleType>) -> Option<Self> {
        let (name, suffix) = match (os, arch, bundle) {
            ("macos", "aarch64", _) => ("darwin-aarch64", "universal.app.tar.gz"),
            ("macos", "x86_64", _) => ("darwin-x86_64", "universal.app.tar.gz"),
            ("windows", "x86_64", _) => ("windows-x86_64", "x64-setup.exe"),
            ("windows", "aarch64", _) => ("windows-aarch64", "arm64-setup.exe"),
            ("linux", "x86_64", Some(BundleType::AppImage)) => {
                ("linux-x86_64-appimage", "amd64.AppImage")
            }
            ("linux", "x86_64", Some(BundleType::Rpm)) => ("linux-x86_64-rpm", "x86_64.rpm"),
            ("linux", "x86_64", Some(BundleType::Deb)) => ("linux-x86_64-deb", "amd64.deb"),
            _ => return None,
        };
        Some(Self { name, suffix })
    }

    pub fn matches(self, version: &str, url: &str) -> bool {
        let Some((base, _)) = version.split_once('+') else {
            return false;
        };
        let tag = version.replace('+', "%2B");
        url == format!("{DOWNLOADS}/v{tag}/TailSync_{base}_{}", self.suffix)
    }
}

/// 같은 제품 버전의 자동 빌드는 +build.N의 정수 순서로만 진행한다.
pub(super) fn newer(current: &Version, build: u64, next: &Version) -> bool {
    let Some(number) = next.build.as_str().strip_prefix("build.") else {
        return false;
    };
    let Ok(candidate) = number.parse::<u64>() else {
        return false;
    };
    if candidate == 0 || number != candidate.to_string() {
        return false;
    }
    match next.cmp_precedence(current) {
        Ordering::Less => false,
        Ordering::Equal => candidate > build,
        Ordering::Greater => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_numeric_builds_without_reinstalling_or_downgrading() {
        let current = Version::parse("1.0.0-rc.3").unwrap();
        let available = |v| newer(&current, 9, &Version::parse(v).unwrap());
        assert!(available("1.0.0-rc.3+build.10"));
        assert!(available("1.0.0+build.1"));
        for version in [
            "0.9.0+build.111",
            "1.0.0-rc.2+build.999",
            "1.0.0-rc.3+build.9",
            "1.0.0-rc.3+build.8",
            "1.0.0+build.0",
            "1.0.0+build.012",
            "1.0.0+other.123",
            "1.0.0",
        ] {
            assert!(!available(version), "{version}");
        }
    }

    #[test]
    fn matches_only_the_expected_signed_release_location() {
        let rpm = Target::resolve("linux", "x86_64", Some(BundleType::Rpm)).unwrap();
        let version = "1.0.0-rc.3+build.42";
        let url = format!("{DOWNLOADS}/v1.0.0-rc.3%2Bbuild.42/TailSync_1.0.0-rc.3_x86_64.rpm");
        assert!(rpm.matches(version, &url));
        assert!(!rpm.matches(version, &url.replace("https:", "http:")));
        assert!(!rpm.matches(version, &url.replace("Fred-Ko", "another")));
        assert!(!rpm.matches(version, &url.replace("42/", "41/")));
        assert!(!rpm.matches(version, &url.replace("x86_64.rpm", "amd64.deb")));
        assert!(Target::resolve("linux", "aarch64", Some(BundleType::Deb)).is_none());
        assert!(Target::resolve("linux", "x86_64", None).is_none());
    }
}
