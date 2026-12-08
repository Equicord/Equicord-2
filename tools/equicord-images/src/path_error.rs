use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct PathError {
    what: PathBuf,
    err: io::Error,
}

impl PathError {
    pub fn at(what: &Path) -> impl Fn(io::Error) -> PathError + Copy + '_ {
        move |err| PathError {
            what: what.to_path_buf(),
            err,
        }
    }
}

impl fmt::Display for PathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.what.display(), self.err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_error_names_the_path_then_the_error() {
        let err = PathError::at(Path::new("images/2.0.7.distro"))(io::Error::other("the disk is full"));
        assert_eq!(err.to_string(), "images/2.0.7.distro: the disk is full");
    }
}
