use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(i32)]
pub enum BuildTarget {
    NoTarget = -2,
    AnyPlayer = -1,
    ValidPlayer = 1,
    StandaloneOSX = 2,
    StandaloneOSXPPC = 3,
    StandaloneOSXIntel = 4,
    StandaloneWindows = 5,
    WebPlayer = 6,
    WebPlayerStreamed = 7,
    Wii = 8,
    IOS = 9,
    PS3 = 10,
    XBOX360 = 11,
    Broadcom = 12,
    Android = 13,
    StandaloneGLESEmu = 14,
    StandaloneGLES20Emu = 15,
    NaCl = 16,
    StandaloneLinux = 17,
    FlashPlayer = 18,
    StandaloneWindows64 = 19,
    WebGL = 20,
    WSAPlayer = 21,
    StandaloneLinux64 = 24,
    StandaloneLinuxUniversal = 25,
    WP8Player = 26,
    StandaloneOSXIntel64 = 27,
    BlackBerry = 28,
    Tizen = 29,
    PSP2 = 30,
    PS4 = 31,
    PSM = 32,
    XboxOne = 33,
    SamsungTV = 34,
    N3DS = 35,
    WiiU = 36,
    TvOS = 37,
    Switch = 38,
    Lumin = 39,
    Stadia = 40,
    CloudRendering = 41,
    GameCoreXboxSeries = 42,
    GameCoreXboxOne = 43,
    PS5 = 44,
    EmbeddedLinux = 45,
    QNX = 46,
    VisionOS = 47,
    Switch2 = 48,
    UnknownPlatform = 9999,
}

impl BuildTarget {
    pub fn from_i32(v: i32) -> Self {
        match v {
            -2 => Self::NoTarget,
            -1 => Self::AnyPlayer,
            1 => Self::ValidPlayer,
            2 => Self::StandaloneOSX,
            3 => Self::StandaloneOSXPPC,
            4 => Self::StandaloneOSXIntel,
            5 => Self::StandaloneWindows,
            6 => Self::WebPlayer,
            7 => Self::WebPlayerStreamed,
            8 => Self::Wii,
            9 => Self::IOS,
            10 => Self::PS3,
            11 => Self::XBOX360,
            12 => Self::Broadcom,
            13 => Self::Android,
            14 => Self::StandaloneGLESEmu,
            15 => Self::StandaloneGLES20Emu,
            16 => Self::NaCl,
            17 => Self::StandaloneLinux,
            18 => Self::FlashPlayer,
            19 => Self::StandaloneWindows64,
            20 => Self::WebGL,
            21 => Self::WSAPlayer,
            24 => Self::StandaloneLinux64,
            25 => Self::StandaloneLinuxUniversal,
            26 => Self::WP8Player,
            27 => Self::StandaloneOSXIntel64,
            28 => Self::BlackBerry,
            29 => Self::Tizen,
            30 => Self::PSP2,
            31 => Self::PS4,
            32 => Self::PSM,
            33 => Self::XboxOne,
            34 => Self::SamsungTV,
            35 => Self::N3DS,
            36 => Self::WiiU,
            37 => Self::TvOS,
            38 => Self::Switch,
            39 => Self::Lumin,
            40 => Self::Stadia,
            41 => Self::CloudRendering,
            42 => Self::GameCoreXboxSeries,
            43 => Self::GameCoreXboxOne,
            44 => Self::PS5,
            45 => Self::EmbeddedLinux,
            46 => Self::QNX,
            47 => Self::VisionOS,
            48 => Self::Switch2,
            _ => Self::UnknownPlatform,
        }
    }

    pub fn display_name(raw: i32, is_tuanjie: bool) -> &'static str {
        if is_tuanjie {
            if let Some(tj) = TuanjieBuildTarget::from_i32(raw) {
                return tj.as_str();
            }
        }
        Self::from_i32(raw).as_str()
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::NoTarget => "NoTarget",
            Self::AnyPlayer => "AnyPlayer",
            Self::ValidPlayer => "ValidPlayer",
            Self::StandaloneOSX => "StandaloneOSX",
            Self::StandaloneOSXPPC => "StandaloneOSXPPC",
            Self::StandaloneOSXIntel => "StandaloneOSXIntel",
            Self::StandaloneWindows => "StandaloneWindows",
            Self::WebPlayer => "WebPlayer",
            Self::WebPlayerStreamed => "WebPlayerStreamed",
            Self::Wii => "Wii",
            Self::IOS => "iOS",
            Self::PS3 => "PS3",
            Self::XBOX360 => "XBOX360",
            Self::Broadcom => "Broadcom",
            Self::Android => "Android",
            Self::StandaloneGLESEmu => "StandaloneGLESEmu",
            Self::StandaloneGLES20Emu => "StandaloneGLES20Emu",
            Self::NaCl => "NaCl",
            Self::StandaloneLinux => "StandaloneLinux",
            Self::FlashPlayer => "FlashPlayer",
            Self::StandaloneWindows64 => "StandaloneWindows64",
            Self::WebGL => "WebGL",
            Self::WSAPlayer => "WSAPlayer",
            Self::StandaloneLinux64 => "StandaloneLinux64",
            Self::StandaloneLinuxUniversal => "StandaloneLinuxUniversal",
            Self::WP8Player => "WP8Player",
            Self::StandaloneOSXIntel64 => "StandaloneOSXIntel64",
            Self::BlackBerry => "BlackBerry",
            Self::Tizen => "Tizen",
            Self::PSP2 => "PSP2",
            Self::PS4 => "PS4",
            Self::PSM => "PSM",
            Self::XboxOne => "XboxOne",
            Self::SamsungTV => "SamsungTV",
            Self::N3DS => "N3DS",
            Self::WiiU => "WiiU",
            Self::TvOS => "tvOS",
            Self::Switch => "Switch",
            Self::Lumin => "Lumin",
            Self::Stadia => "Stadia",
            Self::CloudRendering => "CloudRendering",
            Self::GameCoreXboxSeries => "GameCoreXboxSeries",
            Self::GameCoreXboxOne => "GameCoreXboxOne",
            Self::PS5 => "PS5",
            Self::EmbeddedLinux => "EmbeddedLinux",
            Self::QNX => "QNX",
            Self::VisionOS => "VisionOS",
            Self::Switch2 => "Switch2",
            Self::UnknownPlatform => "UnknownPlatform",
        }
    }
}

impl fmt::Display for BuildTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(i32)]
pub enum TuanjieBuildTarget {
    MiniGame = 47,
    OpenHarmony = 48,
    HMIAndroid = 49,
    ArmLinux = 50,
    ArmLinuxServer = 51,
    VisionOS = 52,
    PlayableAds = 53,
    Switch2 = 54,
}

impl TuanjieBuildTarget {
    pub fn from_i32(v: i32) -> Option<Self> {
        match v {
            47 => Some(Self::MiniGame),
            48 => Some(Self::OpenHarmony),
            49 => Some(Self::HMIAndroid),
            50 => Some(Self::ArmLinux),
            51 => Some(Self::ArmLinuxServer),
            52 => Some(Self::VisionOS),
            53 => Some(Self::PlayableAds),
            54 => Some(Self::Switch2),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::MiniGame => "MiniGame",
            Self::OpenHarmony => "OpenHarmony",
            Self::HMIAndroid => "HMIAndroid",
            Self::ArmLinux => "ArmLinux",
            Self::ArmLinuxServer => "ArmLinuxServer",
            Self::VisionOS => "VisionOS",
            Self::PlayableAds => "PlayableAds",
            Self::Switch2 => "Switch2",
        }
    }
}
