//! Startup paths are resolved before creating any windows. A literal path always wins.
use std::{
    ffi::{OsStr, OsString},
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    File(PathBuf),
    /// One-based source coordinates, as in the command center.
    Location(PathBuf, u32, u32),
    Diff(PathBuf, PathBuf),
}

impl Target {
    pub(crate) fn path(&self) -> &Path {
        match self {
            Self::File(path) | Self::Location(path, ..) | Self::Diff(_, path) => path,
        }
    }
}

fn file(path: &OsStr) -> io::Result<PathBuf> {
    let path = fs::canonicalize(path)?;
    if !path.is_file() {
        return Err(io::Error::other(format!(
            "不是普通文件：{}",
            path.display()
        )));
    }
    Ok(path)
}

fn number(s: &str) -> io::Result<u32> {
    s.parse::<u32>()
        .ok()
        .filter(|n| *n != 0 && s.bytes().all(|b| b.is_ascii_digit()))
        .ok_or_else(|| io::Error::other("行号和列号必须是从 1 开始的正整数"))
}

pub(crate) fn path_arg(arg: OsString, roots: &mut Vec<PathBuf>) -> io::Result<Option<Target>> {
    let path = PathBuf::from(arg);
    match fs::canonicalize(&path) {
        Ok(root) if root.is_dir() => {
            roots.push(root);
            Ok(None)
        }
        Ok(path) if path.is_file() => Ok(Some(Target::File(path))),
        Ok(_) => Err(io::Error::other("参数必须是目录或文件")),
        Err(error) => {
            let Some((base, last)) = path
                .to_str()
                .and_then(|s| s.rsplit_once(':'))
                .filter(|_| error.kind() == io::ErrorKind::NotFound)
            else {
                return Err(error);
            };
            let (name, line, column) = match base.rsplit_once(':') {
                Some((name, line))
                    if !line.is_empty()
                        && line.bytes().all(|b| b.is_ascii_digit())
                        && !Path::new(base).try_exists()? =>
                {
                    (name, number(line)?, number(last)?)
                }
                _ => (base, number(last)?, 1),
            };
            let path = file(OsStr::new(name))?;
            if crate::image_file::supported(&path) {
                return Err(io::Error::other("图片不支持按行列打开"));
            }
            Ok(Some(Target::Location(path, line, column)))
        }
    }
}

pub(crate) fn diff_args(args: &mut impl Iterator<Item = OsString>) -> io::Result<Target> {
    let mut next = || {
        args.next()
            .ok_or_else(|| io::Error::other("--diff 需要左右两个文件"))
    };
    let left = next()?;
    let right = next()?;
    Ok(Target::Diff(file(&left)?, file(&right)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_paths_win_and_diff_requires_two_files() {
        let dir = std::env::temp_dir().join(format!("zj-cli-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let path = dir.join("测试:文件.rs");
        let literal = dir.join("测试:文件.rs:12");
        fs::write(&path, "a").unwrap();
        let parse = |name: &str| path_arg(dir.join(name).into(), &mut vec![]);
        assert_eq!(
            parse("测试:文件.rs:12:2").unwrap(),
            Some(Target::Location(path.clone(), 12, 2))
        );
        assert_eq!(
            parse("测试:文件.rs:12").unwrap(),
            Some(Target::Location(path.clone(), 12, 1))
        );
        for name in [
            "测试:文件.rs:0",
            "测试:文件.rs:1:0",
            "测试:文件.rs:4294967296",
            "测试:文件.rs:2:x",
            "丢失:1",
        ] {
            assert!(parse(name).is_err());
        }
        fs::write(&literal, "b").unwrap();
        assert_eq!(
            parse("测试:文件.rs:12").unwrap(),
            Some(Target::File(literal.clone()))
        );
        let diff =
            |paths: Vec<PathBuf>| diff_args(&mut paths.into_iter().map(PathBuf::into_os_string));
        assert!(diff(vec![path.clone()]).is_err());
        assert!(diff(vec![dir.clone(), path.clone()]).is_err());
        assert_eq!(
            diff(vec![path.clone(), literal.clone()]).unwrap(),
            Target::Diff(path, literal)
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
