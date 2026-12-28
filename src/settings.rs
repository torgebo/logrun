//! Settings from environment variables (`contracts/cli.md`, "Settings").

use crate::limits;
use crate::platform::system;
use crate::report::Printable;
use std::ffi::{CString, OsStr, OsString};
use std::fmt;
use std::os::unix::ffi::{OsStrExt, OsStringExt};

/// Full name of a setting. The prefix is written nowhere else in the code, except in the help.
macro_rules! variable {
    ($name:literal) => {
        concat!("LOGRUN_", $name)
    };
}

const STORE_PATH: &str = variable!("STORE_PATH");
const STORE_SIZE: &str = variable!("STORE_SIZE_MIB_MAX");
const HEAD_SIZE: &str = variable!("HEAD_SIZE_MIB_MAX");
const TAIL_SIZE: &str = variable!("TAIL_SIZE_MIB_MAX");
const STORAGE_WAIT: &str = variable!("STORAGE_WAIT_MS_MAX");
const OUTPUT_WAIT: &str = variable!("OUTPUT_WAIT_MS_MAX");
const GIT_WAIT: &str = variable!("GIT_WAIT_MS_MAX");

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Settings {
    /// `None` if there is no setting and no home directory.
    pub store_path: Option<CString>,
    /// `None` if there is no limit.
    pub store_size_bytes_max: Option<u64>,
    pub head_size_bytes_max: u64,
    pub tail_size_bytes_max: u64,
    pub storage_wait_ms_max: u64,
    /// `None` if there is no limit.
    pub output_wait_ms_max: Option<u64>,
    /// 0 if Git information is not looked up.
    pub git_wait_ms_max: u64,
}

#[derive(Debug, Eq, PartialEq)]
pub enum InvalidSetting {
    /// Name, smallest and largest value, and what was given.
    Number(&'static str, u64, u64, OsString),
    /// The size limit does not leave room for the given number of MiB.
    StoreSize(u64, u64),
    Path(OsString),
}

impl fmt::Display for InvalidSetting {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(name, min, max, value) => {
                let value = Printable(value.as_bytes());
                write!(
                    formatter,
                    "{name} must be a whole number from {min} to {max}, not '{value}'"
                )
            }
            Self::StoreSize(min, value) => {
                write!(formatter, "{STORE_SIZE} must be 0 or at least {min}, not '{value}'")
            }
            Self::Path(value) => {
                let value = Printable(value.as_bytes());
                write!(formatter, "{STORE_PATH} must be the absolute path of a file, not '{value}'")
            }
        }
    }
}

type Variables<'a> = &'a dyn Fn(&str) -> Option<OsString>;

impl Settings {
    /// Reads all settings.
    ///
    /// # Errors
    ///
    /// Fails if a value is invalid or out of range.
    pub fn read(variables: Variables<'_>) -> Result<Self, InvalidSetting> {
        let number = |name, default, min, max| -> Result<u64, InvalidSetting> {
            Ok(optional_number(variables, name, min, max)?.unwrap_or(default))
        };
        let head_mib =
            number(HEAD_SIZE, limits::HEAD_SIZE_MIB_DEFAULT, 0, limits::HEAD_SIZE_MIB_MAX)?;
        let tail_mib =
            number(TAIL_SIZE, limits::TAIL_SIZE_MIB_DEFAULT, 0, limits::TAIL_SIZE_MIB_MAX)?;
        let store_mib =
            number(STORE_SIZE, limits::STORE_SIZE_MIB_DEFAULT, 0, limits::STORE_SIZE_MIB_MAX)?;
        // Room for one run in progress and one finished run, so that something can be deleted.
        let store_mib_min = 2 * (head_mib + tail_mib) + limits::STORE_SIZE_MIB_SPARE;
        assert!(store_mib_min <= limits::STORE_SIZE_MIB_DEFAULT);
        let is_possible = store_mib == 0 || store_mib >= store_mib_min;
        if !is_possible {
            return Err(InvalidSetting::StoreSize(store_mib_min, store_mib));
        }
        let storage_wait_ms_max = number(
            STORAGE_WAIT,
            limits::STORAGE_WAIT_MS_DEFAULT,
            limits::STORAGE_WAIT_MS_MIN,
            limits::STORAGE_WAIT_MS_MAX,
        )?;
        assert!(storage_wait_ms_max >= limits::STORAGE_WAIT_MS_MIN);
        assert!(storage_wait_ms_max <= limits::STORAGE_WAIT_MS_MAX);
        Ok(Self {
            store_path: store_path(variables)?,
            store_size_bytes_max: (store_mib > 0).then_some(store_mib * limits::MEBIBYTE),
            head_size_bytes_max: head_mib * limits::MEBIBYTE,
            tail_size_bytes_max: tail_mib * limits::MEBIBYTE,
            storage_wait_ms_max,
            output_wait_ms_max: optional_number(
                variables,
                OUTPUT_WAIT,
                0,
                limits::OUTPUT_WAIT_MS_MAX,
            )?,
            git_wait_ms_max: number(
                GIT_WAIT,
                limits::GIT_WAIT_MS_DEFAULT,
                0,
                limits::GIT_WAIT_MS_MAX,
            )?,
        })
    }
}

fn optional_number(
    variables: Variables<'_>,
    name: &'static str,
    min: u64,
    max: u64,
) -> Result<Option<u64>, InvalidSetting> {
    assert!(name.len() > variable!("").len());
    assert!(min < max);
    let Some(value) = variables(name) else {
        return Ok(None);
    };
    let bytes = value.as_bytes();
    assert!(!bytes.contains(&0), "the system ends each variable with its first zero");
    let is_decimal = !bytes.is_empty() && bytes.iter().all(u8::is_ascii_digit);
    let number = value.to_str().filter(|_| is_decimal).and_then(|text| text.parse::<u64>().ok());
    match number {
        Some(number) if (min..=max).contains(&number) => {
            assert!(number <= max);
            Ok(Some(number))
        }
        _ => Err(InvalidSetting::Number(name, min, max, value)),
    }
}

fn store_path(variables: Variables<'_>) -> Result<Option<CString>, InvalidSetting> {
    if let Some(path) = variables(STORE_PATH) {
        let bytes = path.as_bytes();
        let is_directory = bytes.ends_with(b"/") || bytes.ends_with(b"/..");
        let is_usable = bytes.starts_with(b"/") && !is_directory;
        if !is_usable {
            return Err(InvalidSetting::Path(path));
        }
        return CString::new(bytes).map(Some).map_err(|_| InvalidSetting::Path(path));
    }
    // Relative directories are invalid here, and the platform's rules say to ignore them.
    let absolute = |name: &str| variables(name).filter(|path| path.as_bytes().starts_with(b"/"));
    let data = system::DATA_DIRECTORY_VARIABLE.and_then(absolute).or_else(|| {
        let home = absolute("HOME")?;
        Some(join(home, system::DATA_DIRECTORY))
    });
    let path = data.map(|data| join(join(data, crate::NAME), concat!("logrun", ".db")));
    assert!(path.as_ref().is_none_or(|path| path.as_bytes().starts_with(b"/")));
    assert!(path.as_ref().is_none_or(|path| path.as_bytes().ends_with(b".db")));
    Ok(path.and_then(|path| CString::new(path.into_vec()).ok()))
}

fn join(directory: OsString, name: &str) -> OsString {
    assert!(!name.is_empty());
    assert!(!name.starts_with('/'));
    let mut path = directory;
    if !path.as_bytes().ends_with(b"/") {
        path.push("/");
    }
    path.push(OsStr::new(name));
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(variables: &[(&str, &str)]) -> Result<Settings, InvalidSetting> {
        Settings::read(&|name| {
            let found = variables.iter().find(|(variable, _)| *variable == name);
            found.map(|(_, value)| OsString::from(value))
        })
    }

    fn path(variables: &[(&str, &str)]) -> Option<String> {
        read(variables).unwrap().store_path.map(|path| path.into_string().unwrap())
    }

    /// Goal: without settings, the documented defaults apply. Method: compare all of them.
    #[test]
    fn defaults_match_the_documentation() {
        let expected = Settings {
            store_path: None,
            store_size_bytes_max: Some(10_240 * limits::MEBIBYTE),
            head_size_bytes_max: 64 * limits::MEBIBYTE,
            tail_size_bytes_max: limits::MEBIBYTE,
            storage_wait_ms_max: 5_000,
            output_wait_ms_max: None,
            git_wait_ms_max: 100,
        };
        assert_eq!(read(&[]), Ok(expected));
    }

    /// Goal: every number is accepted within its range only. Method: try the values at and just
    /// outside both ends.
    #[test]
    fn numbers_are_accepted_within_their_range() {
        let ranges = [
            (HEAD_SIZE, 0, 1024),
            (TAIL_SIZE, 0, 16),
            (STORAGE_WAIT, 10, 60_000),
            (OUTPUT_WAIT, 0, 86_400_000_u64),
            (GIT_WAIT, 0, 10_000),
        ];
        for (name, min, max) in ranges {
            for valid in [min, max] {
                assert!(read(&[(name, &valid.to_string())]).is_ok(), "{name}={valid}");
            }
            assert!(read(&[(name, &(max + 1).to_string())]).is_err());
            assert!(read(&[(name, &(i128::from(min) - 1).to_string())]).is_err());
        }
        assert_eq!(read(&[(OUTPUT_WAIT, "0")]).unwrap().output_wait_ms_max, Some(0));
    }

    /// Goal: only whole decimal numbers count. Method: try other notations.
    #[test]
    fn other_notations_are_rejected() {
        for value in ["", " 1", "1 ", "+1", "-1", "1.0", "0x1", "1M", "99999999999999999999"] {
            assert!(read(&[(TAIL_SIZE, value)]).is_err(), "'{value}'");
        }
    }

    /// Goal: the store always has room for two runs. Method: try the smallest allowed size, one
    /// less, and 0, for default and for changed parts.
    #[test]
    fn the_size_limit_leaves_room_for_two_runs() {
        assert!(read(&[(STORE_SIZE, "194")]).is_ok());
        let error = read(&[(STORE_SIZE, "193")]).unwrap_err();
        assert_eq!(error, InvalidSetting::StoreSize(194, 193));
        assert_eq!(read(&[(STORE_SIZE, "0")]).unwrap().store_size_bytes_max, None);
        let small = [(HEAD_SIZE, "0"), (TAIL_SIZE, "0")];
        assert!(read(&[small[0], small[1], (STORE_SIZE, "64")]).is_ok());
        assert!(read(&[small[0], small[1], (STORE_SIZE, "63")]).is_err());
        assert!(read(&[(STORE_SIZE, &(limits::STORE_SIZE_MIB_MAX + 1).to_string())]).is_err());
    }

    /// Goal: the store is found where the platform keeps data. Method: combine the variables.
    #[test]
    fn the_store_is_in_the_data_directory() {
        let home = ("HOME", "/home/x");
        let expected = |path: &str| Some(path.to_owned());
        assert_eq!(path(&[home]), expected("/home/x/.local/share/logrun/logrun.db"));
        assert_eq!(path(&[home, ("XDG_DATA_HOME", "/d/")]), expected("/d/logrun/logrun.db"));
        let relative = ("XDG_DATA_HOME", "d");
        assert_eq!(path(&[home, relative]), expected("/home/x/.local/share/logrun/logrun.db"));
        assert_eq!(path(&[relative]), None);
        assert_eq!(path(&[home, (STORE_PATH, "/s.db")]), expected("/s.db"));
        for invalid in ["", "s.db", "./s.db", "/", "/directory/", "/directory/.."] {
            assert!(read(&[home, (STORE_PATH, invalid)]).is_err(), "'{invalid}'");
        }
    }
}
