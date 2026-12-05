// What the locators found on one image build, kept in tests/pins/<platform>-<build>.txt as one
// `name = value` line per value. A value that changes between builds belongs in that file, a value
// every build shares is asserted inline in its test. Run the tests with EQUICORD_UPDATE_PINS=1 to
// write the file for a new build, then review the diff.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use crate::utils::image::Image;

const ABSENT: &str = "none";
const UPDATE: &str = "EQUICORD_UPDATE_PINS";
const CI: &str = "CI";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Address(pub usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offset(pub usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Count(pub usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Id(pub usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Byte(pub u8);

pub trait Pinned: Sized + PartialEq + fmt::Debug {
    fn parse(text: &str) -> Option<Self>;
    fn render(&self) -> String;
}

fn hex(text: &str) -> Option<usize> {
    let digits = text.strip_prefix("0x")?;
    if digits.is_empty() || !digits.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    usize::from_str_radix(digits, 16).ok()
}

fn decimal(text: &str) -> Option<usize> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

impl Pinned for Address {
    fn parse(text: &str) -> Option<Self> {
        hex(text).map(Address)
    }

    fn render(&self) -> String {
        format!("{:#x}", self.0)
    }
}

impl Pinned for Offset {
    fn parse(text: &str) -> Option<Self> {
        hex(text).map(Offset)
    }

    fn render(&self) -> String {
        format!("{:#x}", self.0)
    }
}

impl Pinned for Count {
    fn parse(text: &str) -> Option<Self> {
        decimal(text).map(Count)
    }

    fn render(&self) -> String {
        self.0.to_string()
    }
}

impl Pinned for Id {
    fn parse(text: &str) -> Option<Self> {
        decimal(text).map(Id)
    }

    fn render(&self) -> String {
        self.0.to_string()
    }
}

impl Pinned for Byte {
    fn parse(text: &str) -> Option<Self> {
        hex(text).and_then(|value| u8::try_from(value).ok()).map(Byte)
    }

    fn render(&self) -> String {
        format!("{:#04x}", self.0)
    }
}

impl<T: Pinned> Pinned for Option<T> {
    fn parse(text: &str) -> Option<Self> {
        if text == ABSENT {
            Some(None)
        } else {
            T::parse(text).map(Some)
        }
    }

    fn render(&self) -> String {
        match self {
            Some(value) => value.render(),
            None => ABSENT.to_owned(),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum PinError {
    NoFile { path: PathBuf },
    Unreadable { path: PathBuf, reason: String },
    Malformed { line: usize },
    BadName { line: usize },
    Duplicate { name: String, line: usize },
    Missing { name: String },
    Unparsable { name: String, text: String },
}

impl fmt::Display for PinError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PinError::NoFile { path } => write!(f, "There is no pin file {}.", path.display()),
            PinError::Unreadable { path, reason } => write!(f, "Could not read {}: {reason}.", path.display()),
            PinError::Malformed { line } => write!(f, "Line {line} is not a `name = value` line."),
            PinError::BadName { line } => write!(
                f,
                "Line {line} has a name that is not lowercase words, digits and underscores joined by dots."
            ),
            PinError::Duplicate { name, line } => write!(f, "Line {line} pins {name} a second time."),
            PinError::Missing { name } => write!(f, "{name} is not pinned."),
            PinError::Unparsable { name, text } => write!(f, "{name} is pinned to {text:?}, which does not parse."),
        }
    }
}

fn valid_name(name: &str) -> bool {
    name.split('.').all(|part| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_'))
    })
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    values: BTreeMap<String, String>,
}

impl Snapshot {
    pub fn parse(text: &str) -> Result<Snapshot, PinError> {
        let mut values = BTreeMap::new();
        for (index, line) in text.lines().enumerate() {
            let line = line.strip_suffix('\r').unwrap_or(line);
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let number = index + 1;
            let (name, value) = line.split_once(" = ").ok_or(PinError::Malformed { line: number })?;
            if !valid_name(name) {
                return Err(PinError::BadName { line: number });
            }
            if value.is_empty() || value.contains(' ') {
                return Err(PinError::Malformed { line: number });
            }
            if values.insert(name.to_owned(), value.to_owned()).is_some() {
                return Err(PinError::Duplicate {
                    name: name.to_owned(),
                    line: number,
                });
            }
        }
        Ok(Snapshot { values })
    }

    pub fn load(path: &Path) -> Result<Snapshot, PinError> {
        match fs::read_to_string(path) {
            Ok(text) => Snapshot::parse(&text),
            Err(error) if error.kind() == ErrorKind::NotFound => Err(PinError::NoFile { path: path.to_owned() }),
            Err(error) => Err(PinError::Unreadable {
                path: path.to_owned(),
                reason: error.to_string(),
            }),
        }
    }

    pub fn get<T: Pinned>(&self, name: &str) -> Result<T, PinError> {
        let text = self
            .values
            .get(name)
            .ok_or_else(|| PinError::Missing { name: name.to_owned() })?;
        T::parse(text).ok_or_else(|| PinError::Unparsable {
            name: name.to_owned(),
            text: text.clone(),
        })
    }

    pub fn set<T: Pinned>(&mut self, name: &str, value: &T) {
        assert!(valid_name(name), "{name:?} is not a valid pin name.");
        assert!(
            self.values.insert(name.to_owned(), value.render()).is_none(),
            "{name} was pinned twice."
        );
    }

    fn names_under<'a>(&'a self, scope: &'a str) -> impl Iterator<Item = &'a String> {
        self.values
            .keys()
            .filter(move |name| name.strip_prefix(scope).is_some_and(|rest| rest.starts_with('.')))
    }

    pub fn render(&self, header: &str) -> String {
        let mut text = String::new();
        for line in header.lines() {
            text.push_str("# ");
            text.push_str(line);
            text.push('\n');
        }
        for (name, value) in &self.values {
            text.push_str(name);
            text.push_str(" = ");
            text.push_str(value);
            text.push('\n');
        }
        text
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Windows,
    Linux,
    Macos,
}

impl Platform {
    fn name(self) -> &'static str {
        match self {
            Platform::Windows => "windows",
            Platform::Linux => "linux",
            Platform::Macos => "macos",
        }
    }

    fn variable(self) -> &'static str {
        match self {
            Platform::Windows => "EQUICORD_TEST_PE",
            Platform::Linux => "EQUICORD_TEST_ELF",
            Platform::Macos => "EQUICORD_TEST_MACHO",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub platform: Platform,
    pub build: String,
}

impl Identity {
    fn path(&self) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("pins")
            .join(format!("{}-{}.txt", self.platform.name(), self.build))
    }

    fn header(&self) -> String {
        format!(
            "Locator pins for {} build {}.\nWritten by the loader tests with {UPDATE}=1, review the diff.",
            self.platform.name(),
            self.build
        )
    }
}

fn hex_bytes(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn word(bytes: &[u8], at: usize, len: usize) -> Option<usize> {
    Some(
        bytes
            .get(at..at.checked_add(len)?)?
            .iter()
            .rev()
            .fold(0, |value, &byte| value << 8 | byte as usize),
    )
}

#[derive(Debug, PartialEq, Eq)]
pub enum IdentityError {
    UnknownFormat,
    Unreadable,
    NoPeBuild,
    BadProgramHeaders { entry_size: usize },
    NoBuildId,
    EmptyBuildId,
    NoUuid,
}

impl fmt::Display for IdentityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IdentityError::UnknownFormat => write!(f, "The image is not PE, ELF or Mach-O."),
            IdentityError::Unreadable => write!(f, "The image headers run past the mapped image."),
            IdentityError::NoPeBuild => write!(f, "The PE image has no timestamp, size and checksum to name it by."),
            IdentityError::BadProgramHeaders { entry_size } => {
                write!(
                    f,
                    "The ELF program headers are {entry_size} bytes each, too small to read."
                )
            }
            IdentityError::NoBuildId => write!(f, "The ELF image has no GNU build-id note."),
            IdentityError::EmptyBuildId => write!(f, "The ELF image has an empty GNU build-id note."),
            IdentityError::NoUuid => write!(f, "The Mach-O image has no LC_UUID command."),
        }
    }
}

fn elf_build_id(image: &Image) -> Result<String, IdentityError> {
    const PT_NOTE: usize = 4;
    const NT_GNU_BUILD_ID: usize = 3;
    const PROGRAM_HEADER: usize = 0x38;
    let at = |offset: usize| image.base.checked_add(offset).ok_or(IdentityError::Unreadable);
    let header = image.read(image.base, 0x40).ok_or(IdentityError::Unreadable)?;
    let field = |offset, len| word(header, offset, len).ok_or(IdentityError::Unreadable);
    let (phoff, phentsize, phnum) = (field(0x20, 8)?, field(0x36, 2)?, field(0x38, 2)?);
    if phentsize < PROGRAM_HEADER {
        return Err(IdentityError::BadProgramHeaders { entry_size: phentsize });
    }
    let table = image
        .read(at(phoff)?, phentsize * phnum)
        .ok_or(IdentityError::Unreadable)?;
    for entry in table.chunks_exact(phentsize) {
        let field = |offset, len| word(entry, offset, len).ok_or(IdentityError::Unreadable);
        if field(0, 4)? != PT_NOTE {
            continue;
        }
        let notes = image
            .read(at(field(0x10, 8)?)?, field(0x20, 8)?)
            .ok_or(IdentityError::Unreadable)?;
        let mut cursor = 0;
        while let (Some(name_size), Some(desc_size), Some(kind)) = (
            word(notes, cursor, 4),
            word(notes, cursor + 4, 4),
            word(notes, cursor + 8, 4),
        ) {
            let name_at = cursor + 12;
            let desc_at = name_at + name_size.next_multiple_of(4);
            let desc = desc_at
                .checked_add(desc_size)
                .and_then(|end| notes.get(desc_at..end))
                .ok_or(IdentityError::Unreadable)?;
            if kind == NT_GNU_BUILD_ID && notes.get(name_at..name_at + name_size) == Some(&b"GNU\0"[..]) {
                return match desc {
                    [] => Err(IdentityError::EmptyBuildId),
                    _ => Ok(hex_bytes(desc)),
                };
            }
            cursor = desc_at + desc_size.next_multiple_of(4);
        }
    }
    Err(IdentityError::NoBuildId)
}

fn macho_uuid(image: &Image) -> Result<String, IdentityError> {
    const LC_UUID: usize = 0x1b;
    let header = image.read(image.base, 0x20).ok_or(IdentityError::Unreadable)?;
    let field = |offset, len| word(header, offset, len).ok_or(IdentityError::Unreadable);
    let commands = image
        .read(image.base + 0x20, field(0x14, 4)?)
        .ok_or(IdentityError::Unreadable)?;
    let mut cursor = 0;
    for _ in 0..field(0x10, 4)? {
        let field = |offset| word(commands, cursor + offset, 4).ok_or(IdentityError::Unreadable);
        let (kind, size) = (field(0)?, field(4)?);
        if kind == LC_UUID {
            return commands
                .get(cursor + 8..cursor + 24)
                .map(hex_bytes)
                .ok_or(IdentityError::Unreadable);
        }
        cursor = cursor
            .checked_add(size)
            .filter(|_| size >= 8)
            .ok_or(IdentityError::Unreadable)?;
    }
    Err(IdentityError::NoUuid)
}

pub fn identity(image: &Image) -> Result<Identity, IdentityError> {
    let magic = image.read(image.base, 4).ok_or(IdentityError::Unreadable)?;
    let (platform, build) = if magic.starts_with(b"MZ") {
        let build = image.build().ok_or(IdentityError::NoPeBuild)?;
        let (_, build) = build.split_once('-').ok_or(IdentityError::NoPeBuild)?;
        (Platform::Windows, build.to_owned())
    } else if magic == b"\x7fELF" {
        (Platform::Linux, elf_build_id(image)?)
    } else if magic == [0xcf, 0xfa, 0xed, 0xfe] {
        (Platform::Macos, macho_uuid(image)?)
    } else {
        return Err(IdentityError::UnknownFormat);
    };
    Ok(Identity { platform, build })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Run {
    Check,
    Update,
}

#[derive(Debug, PartialEq, Eq)]
struct UpdateInCi;

impl fmt::Display for UpdateInCi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{UPDATE}=1 rewrites the pin files, so it is refused while {CI} is set."
        )
    }
}

fn run_from(update: Option<&OsStr>, ci: Option<&OsStr>) -> Result<Run, UpdateInCi> {
    let in_ci = ci.is_some_and(|value| !value.is_empty());
    match update {
        Some(value) if value == "1" && in_ci => Err(UpdateInCi),
        Some(value) if value == "1" => Ok(Run::Update),
        _ => Ok(Run::Check),
    }
}

fn run() -> Run {
    let (update, ci) = (std::env::var_os(UPDATE), std::env::var_os(CI));
    run_from(update.as_deref(), ci.as_deref()).unwrap_or_else(|refusal| panic!("{refusal}"))
}

#[derive(Debug, PartialEq, Eq)]
enum Change {
    Added { name: String, value: String },
    Changed { name: String, old: String, new: String },
    Dropped { name: String, old: String },
}

impl fmt::Display for Change {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Change::Added { name, value } => write!(f, "added {name} = {value}"),
            Change::Changed { name, old, new } => write!(f, "changed {name} from {old} to {new}"),
            Change::Dropped { name, old } => write!(f, "dropped {name}, was {old}"),
        }
    }
}

impl Change {
    fn name(&self) -> &str {
        match self {
            Change::Added { name, .. } | Change::Changed { name, .. } | Change::Dropped { name, .. } => name,
        }
    }
}

fn merge(file: &mut Snapshot, scope: &str, found: &Snapshot) -> Vec<Change> {
    let names: Vec<String> = file.names_under(scope).cloned().collect();
    let previous: BTreeMap<String, String> = names
        .into_iter()
        .filter_map(|name| file.values.remove_entry(&name))
        .collect();
    let mut changes = Vec::new();
    for (name, old) in &previous {
        match found.values.get(name) {
            None => changes.push(Change::Dropped {
                name: name.clone(),
                old: old.clone(),
            }),
            Some(new) if new != old => changes.push(Change::Changed {
                name: name.clone(),
                old: old.clone(),
                new: new.clone(),
            }),
            Some(_) => {}
        }
    }
    for (name, value) in &found.values {
        if !previous.contains_key(name) {
            changes.push(Change::Added {
                name: name.clone(),
                value: value.clone(),
            });
        }
    }
    changes.sort_by(|one, other| one.name().cmp(other.name()));
    file.values.extend(found.values.clone());
    changes
}

enum Mode {
    Check(Snapshot),
    Update(Snapshot),
}

impl Mode {
    fn stored(&self) -> &Snapshot {
        match self {
            Mode::Check(stored) | Mode::Update(stored) => stored,
        }
    }
}

struct Target {
    path: PathBuf,
    header: String,
    label: String,
    variable: &'static str,
}

impl Identity {
    fn target(&self) -> Target {
        Target {
            path: self.path(),
            header: self.header(),
            label: format!("{} build {}", self.platform.name(), self.build),
            variable: self.platform.variable(),
        }
    }
}

static OPENED: Mutex<Vec<(PathBuf, &'static str)>> = Mutex::new(Vec::new());
static WRITING: Mutex<()> = Mutex::new(());

fn overlaps(one: &str, other: &str) -> bool {
    let under = |inner: &str, outer: &str| inner.strip_prefix(outer).is_some_and(|rest| rest.starts_with('.'));
    one == other || under(one, other) || under(other, one)
}

pub struct Pins {
    base: usize,
    target: Target,
    scope: &'static str,
    mode: Mode,
    found: Snapshot,
}

impl Pins {
    pub fn open(image: &Image, scope: &'static str) -> Pins {
        let identity = identity(image).unwrap_or_else(|error| panic!("{error} So it has no pin file."));
        Pins::begin(identity.target(), image.base, scope, run())
    }

    fn begin(target: Target, base: usize, scope: &'static str, run: Run) -> Pins {
        assert!(valid_name(scope), "{scope:?} is not a valid pin scope.");
        {
            let mut opened = OPENED.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some((_, other)) = opened
                .iter()
                .find(|(at, other)| *at == target.path && overlaps(scope, other))
            {
                panic!("The pin scope {scope} overlaps {other}, every test needs its own.");
            }
            opened.push((target.path.clone(), scope));
        }
        let mode = match (Snapshot::load(&target.path), run) {
            (Ok(stored), Run::Check) => Mode::Check(stored),
            (Ok(stored), Run::Update) => Mode::Update(stored),
            (Err(PinError::NoFile { .. }), Run::Update) => Mode::Update(Snapshot::default()),
            (Err(PinError::NoFile { path }), Run::Check) => panic!(
                "There are no pins for {}. Run `{UPDATE}=1 cargo test -p equicord-loader --features dev -- \
                 --test-threads=1` with {} set, then review the new {}.",
                target.label,
                target.variable,
                path.display()
            ),
            (Err(error), _) => panic!("{}: {error}", target.path.display()),
        };
        Pins {
            base,
            target,
            scope,
            mode,
            found: Snapshot::default(),
        }
    }

    fn full(&self, name: &str) -> String {
        format!("{}.{name}", self.scope)
    }

    pub fn pin<T: Pinned>(&mut self, name: &str, found: T) {
        let full = self.full(name);
        if let Mode::Check(stored) = &self.mode {
            let pinned: T = stored
                .get(&full)
                .unwrap_or_else(|error| panic!("{error} on {}", self.target.label));
            assert!(
                found == pinned,
                "{full} on {} is {}, pinned {}.",
                self.target.label,
                found.render(),
                pinned.render()
            );
        }
        self.found.set(&full, &found);
    }

    pub fn list<T: Pinned>(&mut self, name: &str, found: impl IntoIterator<Item = T>) {
        let found: Vec<T> = found.into_iter().collect();
        self.pin(&format!("{name}.count"), Count(found.len()));
        for (index, value) in found.into_iter().enumerate() {
            self.pin(&format!("{name}.{index}"), value);
        }
    }

    pub fn address(&mut self, name: &str, at: usize) {
        let rva = at.checked_sub(self.base).expect("an address inside the image");
        self.pin(name, Address(rva));
    }

    pub fn addresses(&mut self, name: &str, found: impl IntoIterator<Item = usize>) {
        let base = self.base;
        let rvas: Vec<Address> = found
            .into_iter()
            .map(|at| Address(at.checked_sub(base).expect("an address inside the image")))
            .collect();
        self.list(name, rvas);
    }

    pub fn offset(&mut self, name: &str, found: usize) {
        self.pin(name, Offset(found));
    }

    pub fn offsets(&mut self, name: &str, found: impl IntoIterator<Item = usize>) {
        self.list(name, found.into_iter().map(Offset));
    }

    pub fn input_address(&mut self, name: &str) -> Option<usize> {
        self.input::<Address>(name).map(|Address(rva)| self.base + rva)
    }

    pub fn input<T: Pinned>(&mut self, name: &str) -> Option<T> {
        let full = self.full(name);
        match (self.mode.stored().get::<T>(&full), &self.mode) {
            (Ok(value), _) => {
                self.found.set(&full, &value);
                Some(value)
            }
            (Err(PinError::Missing { .. }), Mode::Update(_)) => {
                println!(
                    "{full} is an input, find it by hand and add it to {}.",
                    self.target.path.display()
                );
                None
            }
            (Err(error), _) => panic!("{error} on {}", self.target.label),
        }
    }

    fn write(&self) -> Vec<Change> {
        let path = &self.target.path;
        let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
        let mut file = match Snapshot::load(path) {
            Ok(snapshot) => snapshot,
            Err(PinError::NoFile { .. }) => Snapshot::default(),
            Err(error) => panic!("{}: {error}", path.display()),
        };
        let changes = merge(&mut file, self.scope, &self.found);
        fs::create_dir_all(path.parent().expect("a pin file has a folder")).unwrap();
        let temporary = path.with_extension("txt.tmp");
        fs::write(&temporary, file.render(&self.target.header)).unwrap();
        fs::rename(&temporary, path).unwrap();
        changes
    }
}

impl Drop for Pins {
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        match &self.mode {
            Mode::Update(_) => {
                let mut report = std::io::stderr().lock();
                for change in self.write() {
                    let _ = writeln!(report, "{}: {change}", self.target.label);
                }
            }
            Mode::Check(stored) => {
                let unchecked: Vec<&String> = stored
                    .names_under(self.scope)
                    .filter(|name| !self.found.values.contains_key(*name))
                    .collect();
                assert!(
                    unchecked.is_empty(),
                    "{} pins {unchecked:?}, which no test checked. Run with {UPDATE}=1 to drop them.",
                    self.target.label
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        identity, merge, run_from, Address, Byte, Change, Count, IdentityError, Offset, PinError, Pins, Run, Snapshot,
        Target, UpdateInCi,
    };
    use crate::utils::image::Image;
    use std::ffi::OsStr;
    use std::path::Path;

    fn elf(entry_size: u16, note: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0u8; 0x100];
        bytes[..4].copy_from_slice(b"\x7fELF");
        bytes[0x20..0x28].copy_from_slice(&0x40u64.to_le_bytes());
        bytes[0x36..0x38].copy_from_slice(&entry_size.to_le_bytes());
        bytes[0x38..0x3a].copy_from_slice(&1u16.to_le_bytes());
        bytes[0x40..0x44].copy_from_slice(&4u32.to_le_bytes());
        bytes[0x50..0x58].copy_from_slice(&0x80u64.to_le_bytes());
        bytes[0x60..0x68].copy_from_slice(&(note.len() as u64).to_le_bytes());
        bytes[0x80..0x80 + note.len()].copy_from_slice(note);
        bytes
    }

    fn build_id_note(id: &[u8]) -> Vec<u8> {
        let mut note = Vec::new();
        note.extend(4u32.to_le_bytes());
        note.extend((id.len() as u32).to_le_bytes());
        note.extend(3u32.to_le_bytes());
        note.extend(b"GNU\0");
        note.extend(id);
        note
    }

    fn identify(bytes: &[u8]) -> Result<String, IdentityError> {
        identity(&Image::new(bytes.as_ptr() as usize, bytes.len())).map(|identity| identity.build)
    }

    fn scratch(test: &str, text: &str) -> Target {
        let folder = std::env::temp_dir().join(format!("equicord-pins-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join(format!("{test}.txt"));
        std::fs::write(&path, text).unwrap();
        Target {
            path,
            header: "A made-up build.".to_owned(),
            label: "made-up build 1".to_owned(),
            variable: "EQUICORD_TEST_PE",
        }
    }

    #[test]
    #[should_panic(expected = "a.items.count on made-up build 1 is 1, pinned 2.")]
    fn a_shorter_list_fails_on_its_count() {
        let target = scratch(
            "shorter_list",
            "a.items.count = 2
a.items.0 = 0x10
a.items.1 = 0x20
",
        );
        let mut pins = Pins::begin(target, 0, "a", Run::Check);
        pins.list("items", [Address(0x10)]);
    }

    #[test]
    fn an_update_reports_every_added_changed_and_dropped_name() {
        let mut file = Snapshot::parse(
            "a.kept = 0x1
a.moved = 0x2
a.gone = 0x3
b.other = 0x4
",
        )
        .unwrap();
        let found = Snapshot::parse(
            "a.kept = 0x1
a.moved = 0x5
a.new = 0x6
",
        )
        .unwrap();
        assert_eq!(
            merge(&mut file, "a", &found),
            vec![
                Change::Dropped {
                    name: "a.gone".to_owned(),
                    old: "0x3".to_owned()
                },
                Change::Changed {
                    name: "a.moved".to_owned(),
                    old: "0x2".to_owned(),
                    new: "0x5".to_owned()
                },
                Change::Added {
                    name: "a.new".to_owned(),
                    value: "0x6".to_owned()
                },
            ]
        );
        assert_eq!(
            file,
            Snapshot::parse(
                "a.kept = 0x1
a.moved = 0x5
a.new = 0x6
b.other = 0x4
"
            )
            .unwrap()
        );
        assert_eq!(
            Change::Changed {
                name: "a.moved".to_owned(),
                old: "0x2".to_owned(),
                new: "0x5".to_owned()
            }
            .to_string(),
            "changed a.moved from 0x2 to 0x5"
        );
    }

    #[test]
    fn update_mode_is_refused_in_ci() {
        let one = Some(OsStr::new("1"));
        assert_eq!(run_from(one, Some(OsStr::new("true"))), Err(UpdateInCi));
        assert_eq!(run_from(one, None), Ok(Run::Update));
        assert_eq!(run_from(one, Some(OsStr::new(""))), Ok(Run::Update));
        assert_eq!(run_from(None, Some(OsStr::new("true"))), Ok(Run::Check));
        assert_eq!(run_from(Some(OsStr::new("0")), None), Ok(Run::Check));
    }

    #[test]
    fn reads_the_gnu_build_id_of_an_elf_image() {
        assert_eq!(
            identify(&elf(0x38, &build_id_note(&[0xd4, 0x21, 0x3d]))),
            Ok("d4213d".to_owned())
        );
    }

    #[test]
    fn refuses_elf_program_headers_too_small_to_read() {
        let note = build_id_note(&[0xd4]);
        assert_eq!(
            identify(&elf(0, &note)),
            Err(IdentityError::BadProgramHeaders { entry_size: 0 })
        );
        assert_eq!(
            identify(&elf(0x20, &note)),
            Err(IdentityError::BadProgramHeaders { entry_size: 0x20 })
        );
    }

    #[test]
    fn refuses_an_empty_elf_build_id() {
        assert_eq!(
            identify(&elf(0x38, &build_id_note(&[]))),
            Err(IdentityError::EmptyBuildId)
        );
    }

    #[test]
    fn refuses_an_elf_image_without_a_build_id() {
        assert_eq!(identify(&elf(0x38, &[])), Err(IdentityError::NoBuildId));
    }

    const TEXT: &str = "# A made-up build.\na.list.0 = 0x10\na.list.1 = 0x20\nb.count = 3\nb.missing = none\n";

    #[test]
    fn reads_each_kind_of_value_by_name() {
        let snapshot = Snapshot::parse(TEXT).unwrap();
        assert_eq!(snapshot.get::<Address>("a.list.1"), Ok(Address(0x20)));
        assert_eq!(snapshot.get::<Offset>("a.list.0"), Ok(Offset(0x10)));
        assert_eq!(snapshot.get::<Count>("b.count"), Ok(Count(3)));
        assert_eq!(snapshot.get::<Option<Offset>>("b.missing"), Ok(None));
        assert_eq!(snapshot.get::<Byte>("a.list.0"), Ok(Byte(0x10)));
    }

    #[test]
    fn a_build_without_a_file_has_no_pins() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/pins/nowhere-1.txt");
        assert_eq!(Snapshot::load(&path), Err(PinError::NoFile { path: path.clone() }));
    }

    #[test]
    fn a_name_not_in_the_file_is_missing() {
        let snapshot = Snapshot::parse(TEXT).unwrap();
        assert_eq!(
            snapshot.get::<Count>("b.counts"),
            Err(PinError::Missing {
                name: "b.counts".to_owned()
            })
        );
    }

    #[test]
    fn a_value_of_the_wrong_kind_does_not_parse() {
        let snapshot = Snapshot::parse(TEXT).unwrap();
        assert_eq!(
            snapshot.get::<Count>("a.list.0"),
            Err(PinError::Unparsable {
                name: "a.list.0".to_owned(),
                text: "0x10".to_owned()
            })
        );
        assert_eq!(
            snapshot.get::<Address>("b.count"),
            Err(PinError::Unparsable {
                name: "b.count".to_owned(),
                text: "3".to_owned()
            })
        );
        let big = Snapshot::parse("a.byte = 0x100\n").unwrap();
        assert_eq!(
            big.get::<Byte>("a.byte"),
            Err(PinError::Unparsable {
                name: "a.byte".to_owned(),
                text: "0x100".to_owned()
            })
        );
    }

    #[test]
    fn a_name_pinned_twice_is_refused() {
        assert_eq!(
            Snapshot::parse("a.b = 1\nc = 2\na.b = 3\n"),
            Err(PinError::Duplicate {
                name: "a.b".to_owned(),
                line: 3
            })
        );
    }

    #[test]
    fn refuses_lines_that_are_not_pins() {
        assert_eq!(Snapshot::parse("a.b 1\n"), Err(PinError::Malformed { line: 1 }));
        assert_eq!(Snapshot::parse("a.b = 1 2\n"), Err(PinError::Malformed { line: 1 }));
        assert_eq!(Snapshot::parse("\nA.b = 1\n"), Err(PinError::BadName { line: 2 }));
        assert_eq!(Snapshot::parse("a..b = 1\n"), Err(PinError::BadName { line: 1 }));
    }

    #[test]
    fn renders_names_sorted_with_the_header() {
        let snapshot = Snapshot::parse("b.count = 3\r\na.list.1 = 0x20\na.list.0 = 0x10\nb.missing = none\n").unwrap();
        assert_eq!(snapshot.render("A made-up build."), TEXT);
    }

    #[test]
    fn values_set_by_kind_round_trip() {
        let mut snapshot = Snapshot::default();
        snapshot.set("b.count", &Count(3));
        snapshot.set("a.list.1", &Address(0x20));
        snapshot.set("a.list.0", &Offset(0x10));
        snapshot.set("b.missing", &None::<Offset>);
        let text = snapshot.render("A made-up build.");
        assert_eq!(text, TEXT);
        assert_eq!(Snapshot::parse(&text), Ok(snapshot));
    }

    #[test]
    #[should_panic(expected = "a.b was pinned twice.")]
    fn setting_a_name_twice_fails() {
        let mut snapshot = Snapshot::default();
        snapshot.set("a.b", &Count(1));
        snapshot.set("a.b", &Count(2));
    }
}
