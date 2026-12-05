use std::fmt;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Os {
    Windows,
    Linux,
    Macos,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arch {
    X64,
    Arm64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Target {
    pub os: Os,
    pub arch: Arch,
}

pub const DEFAULT_TARGETS: [Target; 3] = [
    Target {
        os: Os::Windows,
        arch: Arch::X64,
    },
    Target {
        os: Os::Linux,
        arch: Arch::X64,
    },
    Target {
        os: Os::Macos,
        arch: Arch::Arm64,
    },
];

impl Os {
    pub fn server_name(self) -> &'static str {
        match self {
            Os::Windows => "win",
            Os::Linux => "linux",
            Os::Macos => "osx",
        }
    }

    pub fn test_variable(self) -> &'static str {
        match self {
            Os::Windows => "EQUICORD_TEST_PE",
            Os::Linux => "EQUICORD_TEST_ELF",
            Os::Macos => "EQUICORD_TEST_MACHO",
        }
    }

    pub fn binary_candidates(self) -> &'static [&'static str] {
        match self {
            Os::Windows => &["DiscordDevelopment.exe", "Discord.exe"],
            Os::Linux => &["bin/DiscordDevelopment"],
            Os::Macos => &["Discord Development.app/Contents/MacOS/Discord Development"],
        }
    }

    fn parse(text: &str) -> Option<Os> {
        match text {
            "win" => Some(Os::Windows),
            "linux" => Some(Os::Linux),
            "osx" => Some(Os::Macos),
            _ => None,
        }
    }
}

impl Arch {
    pub fn server_name(self) -> &'static str {
        match self {
            Arch::X64 => "x64",
            Arch::Arm64 => "arm64",
        }
    }

    fn parse(text: &str) -> Option<Arch> {
        match text {
            "x64" => Some(Arch::X64),
            "arm64" => Some(Arch::Arm64),
            _ => None,
        }
    }
}

impl Target {
    pub fn parse(text: &str) -> Result<Target, String> {
        let bad = || format!("Unknown target {text:?}, use win, linux or osx with x64 or arm64, like osx-arm64.");
        let (os, arch) = text.split_once('-').ok_or_else(bad)?;
        Ok(Target {
            os: Os::parse(os).ok_or_else(bad)?,
            arch: Arch::parse(arch).ok_or_else(bad)?,
        })
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-{}", self.os.server_name(), self.arch.server_name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_each_platform_and_arch() {
        assert_eq!(
            Target::parse("win-x64"),
            Ok(Target {
                os: Os::Windows,
                arch: Arch::X64
            })
        );
        assert_eq!(
            Target::parse("linux-arm64"),
            Ok(Target {
                os: Os::Linux,
                arch: Arch::Arm64
            })
        );
        assert_eq!(
            Target::parse("osx-arm64"),
            Ok(Target {
                os: Os::Macos,
                arch: Arch::Arm64
            })
        );
    }

    #[test]
    fn refuses_unknown_names() {
        assert!(Target::parse("windows-x64").is_err());
        assert!(Target::parse("osx").is_err());
        assert!(Target::parse("linux-x86").is_err());
    }

    #[test]
    fn labels_round_trip() {
        assert_eq!(
            Target {
                os: Os::Macos,
                arch: Arch::X64
            }
            .to_string(),
            "osx-x64"
        );
    }
}
