use crate::error::{AssetStudioError, Result};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::fmt;

pub mod build_types {
    pub const ALPHA: &str = "a";
    pub const BETA: &str = "b";
    pub const FINAL: &str = "f";
    pub const PATCH: &str = "p";
    pub const TUANJIE: &str = "t";
}

/// Unity / Tuanjie engine version representation faithfully matching AssetStudioMod's UnityVersion.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnityVersion {
    pub major: i32,
    pub minor: i32,
    pub patch: i32,
    pub build: i32,
    pub build_type: Option<String>,
    pub full_version: String,
}

impl Default for UnityVersion {
    fn default() -> Self {
        Self::stripped()
    }
}

impl UnityVersion {
    pub fn stripped() -> Self {
        Self {
            major: 0,
            minor: 0,
            patch: 0,
            build: 0,
            build_type: None,
            full_version: "0.0.0".to_string(),
        }
    }

    pub fn new(major: i32, minor: i32, patch: i32) -> Self {
        let is_stripped = major == 0 && minor == 0 && patch == 0;
        let mut full_version = format!("{major}.{minor}.{patch}");
        let (build, build_type) = if !is_stripped {
            full_version.push_str("f1");
            (1, Some(build_types::FINAL.to_string()))
        } else {
            (0, None)
        };
        Self {
            major,
            minor,
            patch,
            build,
            build_type,
            full_version,
        }
    }

    pub fn with_build(
        major: i32,
        minor: i32,
        patch: i32,
        build: i32,
        build_type: Option<String>,
    ) -> Self {
        let bt = build_type.clone().unwrap_or_default();
        let full_version = if bt.is_empty() {
            format!("{major}.{minor}.{patch}")
        } else {
            format!("{major}.{minor}.{patch}{bt}{build}")
        };
        Self {
            major,
            minor,
            patch,
            build,
            build_type,
            full_version,
        }
    }

    /// Parses Unity version strings such as "2022.3.2f1", "6000.0.10f1", "2022.3.62t8", "5.x.x" (fails), "0.0.0".
    pub fn parse(version_str: &str) -> Result<Self> {
        let trimmed = version_str.trim();
        if trimmed.is_empty() {
            return Err(AssetStudioError::InvalidUnityVersion(
                "empty version string".to_string(),
            ));
        }

        // Extract digit runs and non-digit runs matching C# Regex `\d+` and `\D+`.
        let mut nums: Vec<i32> = Vec::new();
        let mut non_digits: Vec<String> = Vec::new();

        let bytes = trimmed.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i].is_ascii_digit() {
                let start = i;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                let val = trimmed[start..i]
                    .parse::<i32>()
                    .map_err(|_| AssetStudioError::InvalidUnityVersion(trimmed.to_string()))?;
                nums.push(val);
            } else {
                let start = i;
                while i < bytes.len() && !bytes[i].is_ascii_digit() {
                    i += 1;
                }
                non_digits.push(trimmed[start..i].to_string());
            }
        }

        if nums.len() < 3 {
            return Err(AssetStudioError::InvalidUnityVersion(trimmed.to_string()));
        }

        let major = nums[0];
        let minor = nums[1];
        let patch = nums[2];
        let build = if nums.len() >= 4 { nums[3] } else { 0 };
        let build_type = if non_digits.len() > 2 {
            Some(non_digits[2].clone())
        } else {
            None
        };

        Ok(Self {
            major,
            minor,
            patch,
            build,
            build_type,
            full_version: trimmed.to_string(),
        })
    }

    pub fn try_parse(version_str: &str) -> Option<Self> {
        Self::parse(version_str).ok()
    }

    pub fn is_stripped(&self) -> bool {
        self.major == 0 && self.minor == 0 && self.patch == 0
    }

    pub fn is_alpha(&self) -> bool {
        self.build_type.as_deref() == Some(build_types::ALPHA)
    }

    pub fn is_beta(&self) -> bool {
        self.build_type.as_deref() == Some(build_types::BETA)
    }

    pub fn is_patch(&self) -> bool {
        self.build_type.as_deref() == Some(build_types::PATCH)
    }

    pub fn is_tuanjie(&self) -> bool {
        self.build_type.as_deref() == Some(build_types::TUANJIE) && self.ge_tuple3(2022, 3, 2)
    }

    // Tuple comparisons matching AssetStudioMod's UnityVersion operators
    #[inline]
    pub fn cmp_major(&self, major: i32) -> Ordering {
        self.major.cmp(&major)
    }

    #[inline]
    pub fn cmp_tuple2(&self, major: i32, minor: i32) -> Ordering {
        (self.major, self.minor).cmp(&(major, minor))
    }

    #[inline]
    pub fn cmp_tuple3(&self, major: i32, minor: i32, patch: i32) -> Ordering {
        (self.major, self.minor, self.patch).cmp(&(major, minor, patch))
    }

    #[inline]
    pub fn cmp_tuple4(&self, major: i32, minor: i32, patch: i32, build: i32) -> Ordering {
        (self.major, self.minor, self.patch, self.build).cmp(&(major, minor, patch, build))
    }

    #[inline]
    pub fn eq_major(&self, major: i32) -> bool {
        self.major == major
    }
    #[inline]
    pub fn lt_major(&self, major: i32) -> bool {
        self.major < major
    }
    #[inline]
    pub fn le_major(&self, major: i32) -> bool {
        self.major <= major
    }
    #[inline]
    pub fn gt_major(&self, major: i32) -> bool {
        self.major > major
    }
    #[inline]
    pub fn ge_major(&self, major: i32) -> bool {
        self.major >= major
    }

    #[inline]
    pub fn eq_tuple2(&self, major: i32, minor: i32) -> bool {
        self.cmp_tuple2(major, minor) == Ordering::Equal
    }
    #[inline]
    pub fn lt_tuple2(&self, major: i32, minor: i32) -> bool {
        self.cmp_tuple2(major, minor) == Ordering::Less
    }
    #[inline]
    pub fn le_tuple2(&self, major: i32, minor: i32) -> bool {
        self.cmp_tuple2(major, minor) != Ordering::Greater
    }
    #[inline]
    pub fn gt_tuple2(&self, major: i32, minor: i32) -> bool {
        self.cmp_tuple2(major, minor) == Ordering::Greater
    }
    #[inline]
    pub fn ge_tuple2(&self, major: i32, minor: i32) -> bool {
        self.cmp_tuple2(major, minor) != Ordering::Less
    }

    #[inline]
    pub fn eq_tuple3(&self, major: i32, minor: i32, patch: i32) -> bool {
        self.cmp_tuple3(major, minor, patch) == Ordering::Equal
    }
    #[inline]
    pub fn lt_tuple3(&self, major: i32, minor: i32, patch: i32) -> bool {
        self.cmp_tuple3(major, minor, patch) == Ordering::Less
    }
    #[inline]
    pub fn le_tuple3(&self, major: i32, minor: i32, patch: i32) -> bool {
        self.cmp_tuple3(major, minor, patch) != Ordering::Greater
    }
    #[inline]
    pub fn gt_tuple3(&self, major: i32, minor: i32, patch: i32) -> bool {
        self.cmp_tuple3(major, minor, patch) == Ordering::Greater
    }
    #[inline]
    pub fn ge_tuple3(&self, major: i32, minor: i32, patch: i32) -> bool {
        self.cmp_tuple3(major, minor, patch) != Ordering::Less
    }

    #[inline]
    pub fn eq_tuple4(&self, major: i32, minor: i32, patch: i32, build: i32) -> bool {
        self.cmp_tuple4(major, minor, patch, build) == Ordering::Equal
    }
    #[inline]
    pub fn lt_tuple4(&self, major: i32, minor: i32, patch: i32, build: i32) -> bool {
        self.cmp_tuple4(major, minor, patch, build) == Ordering::Less
    }
    #[inline]
    pub fn le_tuple4(&self, major: i32, minor: i32, patch: i32, build: i32) -> bool {
        self.cmp_tuple4(major, minor, patch, build) != Ordering::Greater
    }
    #[inline]
    pub fn gt_tuple4(&self, major: i32, minor: i32, patch: i32, build: i32) -> bool {
        self.cmp_tuple4(major, minor, patch, build) == Ordering::Greater
    }
    #[inline]
    pub fn ge_tuple4(&self, major: i32, minor: i32, patch: i32, build: i32) -> bool {
        self.cmp_tuple4(major, minor, patch, build) != Ordering::Less
    }

    #[inline]
    pub fn in_range_2_2(&self, lo: (i32, i32), hi: (i32, i32)) -> bool {
        self.ge_tuple2(lo.0, lo.1) && self.lt_tuple2(hi.0, hi.1)
    }

    #[inline]
    pub fn in_range_1_3(&self, lo: i32, hi: (i32, i32, i32)) -> bool {
        self.ge_major(lo) && self.lt_tuple3(hi.0, hi.1, hi.2)
    }

    #[inline]
    pub fn in_range_3_1(&self, lo: (i32, i32, i32), hi: i32) -> bool {
        self.ge_tuple3(lo.0, lo.1, lo.2) && self.lt_major(hi)
    }

    #[inline]
    pub fn in_range_4_4(&self, lo: (i32, i32, i32, i32), hi: (i32, i32, i32, i32)) -> bool {
        self.ge_tuple4(lo.0, lo.1, lo.2, lo.3) && self.lt_tuple4(hi.0, hi.1, hi.2, hi.3)
    }
}

impl PartialEq for UnityVersion {
    fn eq(&self, other: &Self) -> bool {
        (self.major, self.minor, self.patch) == (other.major, other.minor, other.patch)
    }
}

impl Eq for UnityVersion {}

impl PartialOrd for UnityVersion {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for UnityVersion {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch))
    }
}

impl fmt::Display for UnityVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.full_version)
    }
}
